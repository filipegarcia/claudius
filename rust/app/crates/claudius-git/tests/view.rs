//! The Git page in a headless window (`TestAppContext`, CoreText) over the
//! fixture: picking a change shows its diff, stage / unstage / discard send
//! their requests, the commit gate, the draft, the branch switcher's
//! checkout, the errors as the TS shows them, the poll and the keys.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_git::branches::BranchAction;
use claudius_git::changes::DiffMode;
use claudius_git::console::ConsoleStatus;
use claudius_git::data::{DeleteTarget, GitData, GitFuture, MergeFuture, RemoteOp, StageOp};
use claudius_git::fixture::{Call, FixtureGitData};
use claudius_git::page::{GitPage, Scope};
use claudius_git::types::CommitPrefixConfig;
use claudius_git::types::{
    BranchInfo, CommitOk, DiffPayload, FilePayload, GitFileChange, GitStatusPayload, ShellOut,
};
use claudius_git::view::{GitEvent, GitScreen};
use claudius_gpui_theme::ThemeName;
use futures::FutureExt as _;
use futures::channel::oneshot;
use futures::future::BoxFuture;
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;

const WS: &str = "wks_3f2a9c81d0e4";
const PAGE: &str = "app/[workspaceId]/git/page.tsx";
const LIST: &str = "components/git/ChangesList.tsx";
const VIEWER: &str = "components/git/DiffViewer.tsx";
const POLL: &str = "lib/client/git-poll.ts";
const GONE: &str = "docs/old-notes.md";

struct Ui {
    screen: Entity<GitScreen>,
    data: FixtureGitData,
    events: Arc<Mutex<Vec<GitEvent>>>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_git::view::bind(cx);
    });
    cx
}

fn scope(prefix: Option<CommitPrefixConfig>) -> Scope {
    Scope {
        id: WS.into(),
        name: "claudius".into(),
        root_path: "/Users/demo/src/claudius".into(),
        commit_prefix: prefix,
    }
}

fn open(app: &mut TestAppContext) -> Ui {
    open_with(app, FixtureGitData::demo(), None)
}

fn open_with(
    app: &mut TestAppContext,
    data: FixtureGitData,
    prefix: Option<CommitPrefixConfig>,
) -> Ui {
    let git: Arc<dyn GitData> = Arc::new(data.clone());
    open_over(app, data, git, prefix)
}

/// The page over `git` (`data` is the fixture behind it, for its calls).
fn open_over(
    app: &mut TestAppContext,
    data: FixtureGitData,
    git: Arc<dyn GitData>,
    prefix: Option<CommitPrefixConfig>,
) -> Ui {
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| GitScreen::new(git, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &GitEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(scope(prefix)), ThemeName::Dark, cx));
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn keys(&mut self, keystrokes: &str) {
        self.cx.simulate_keystrokes(keystrokes);
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&GitPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn remount(&mut self) {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.sync(None, ThemeName::Dark, cx);
                s.sync(Some(scope(None)), ThemeName::Dark, cx);
            })
        });
        self.settle();
    }

    fn check(&mut self, mode: &str, path: &str) {
        self.click(&format!("change-check-{mode}-{path}"));
    }

    fn last_console(&mut self) -> (String, ConsoleStatus, String) {
        self.page(|p| {
            let e = p.console.entries.last().expect("a console entry");
            (e.command.clone(), e.status, e.output.clone())
        })
    }
}

#[test]
fn the_page_loads_the_status_the_draft_and_the_badge() {
    let mut app = app();
    let mut ui = open(&mut app);
    assert!(ui.drawn("git-screen"));
    assert!(ui.drawn("changes-list"));
    let calls = ui.data.calls();
    assert_eq!(calls[0], Call::Status);
    assert!(calls.contains(&Call::GetDraft));
    assert!(calls.contains(&Call::PrStatus));
    // The groups and their rows (a partial file in Staged only: its
    // unstaged side is the diff's toggle).
    for sel in [
        "changes-group-staged",
        "changes-group-unstaged",
        "changes-group-untracked",
        &format!("change-row-staged-{PAGE}"),
        &format!("change-row-worktree-{LIST}"),
        &format!("change-row-untracked-{POLL}"),
        "pr-badge",
        "ahead-behind",
        "pull-badge",
        "push-badge",
        "diff-none",
    ] {
        assert!(ui.drawn(sel), "{sel}");
    }
    assert_eq!(
        ui.page(|p| p.pr_badge.as_ref().map(|b| b.number)),
        Some(4716.)
    );
}

#[test]
fn selecting_a_change_shows_its_diff() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.clear_calls();
    // A file gone from disk: the read-only DiffViewer (GitFileView.tsx:123).
    ui.click(&format!("change-row-worktree-{GONE}"));
    assert_eq!(
        ui.data.actions(),
        vec![Call::Diff {
            path: GONE.into(),
            mode: DiffMode::Worktree
        }]
    );
    assert!(ui.drawn("diff-pane"));
    assert!(ui.drawn("diff-rows"));
    assert!(ui.drawn("diff-row-0"));
    assert!(!ui.drawn("git-file-editor"));
    let rows = ui.page(|p| {
        let d = p.diff.payload.clone().unwrap();
        claudius_git::diff::parse_unified_diff(&d.diff).len()
    });
    assert!(ui.drawn(&format!("diff-row-{}", rows - 1)));
    // A file on disk: the editor (U12b), its file and HEAD side read first
    // (the child's effects run before GitFileView's).
    ui.data.clear_calls();
    ui.click(&format!("change-row-staged-{PAGE}"));
    assert_eq!(
        ui.data.actions(),
        vec![
            Call::ReadFile { path: PAGE.into() },
            Call::Show {
                path: PAGE.into(),
                rev: "HEAD".into()
            },
            Call::Diff {
                path: PAGE.into(),
                mode: DiffMode::Staged
            }
        ]
    );
    assert!(ui.drawn("git-file-editor"));
    assert!(!ui.drawn("diff-rows"));
    // A partial file gets the Staged / Unstaged toggle.
    assert!(ui.drawn("diff-mode-toggle"));
    ui.data.clear_calls();
    ui.click("diff-mode-worktree");
    assert_eq!(
        ui.data.actions(),
        vec![
            Call::Show {
                path: PAGE.into(),
                rev: String::new()
            },
            Call::Diff {
                path: PAGE.into(),
                mode: DiffMode::Worktree
            }
        ]
    );
    // A plain change shows its mode as a label.
    ui.click(&format!("change-row-worktree-{LIST}"));
    assert!(ui.drawn("diff-mode-label"));
    assert!(!ui.drawn("diff-mode-toggle"));
}

#[test]
fn a_diff_error_shows_in_the_pane() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.fail("diff", "fatal: bad revision 'HEAD'");
    ui.click(&format!("change-row-worktree-{GONE}"));
    assert!(ui.drawn("diff-error"));
    assert_eq!(
        ui.page(|p| p.diff.error.clone()),
        Some("fatal: bad revision 'HEAD'".into())
    );
    // A file on disk shows the editor; the diff's error only drops its
    // stripes (GitFileView passes `diff?.diff`, never `diffError`).
    ui.click(&format!("change-row-worktree-{LIST}"));
    assert!(ui.drawn("git-file-editor"));
    assert!(!ui.drawn("diff-error"));
}

#[test]
fn the_arrows_walk_the_changes() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click(&format!("change-row-staged-{PAGE}"));
    assert!(!ui.drawn(&format!("change-row-worktree-{PAGE}")));
    // Past the staged group's last row: the first changed one.
    ui.keys("down");
    let sel = ui.page(|p| p.selected.clone().unwrap());
    assert_eq!((sel.path.as_str(), sel.mode), (LIST, DiffMode::Worktree));
    ui.keys("up");
    let sel = ui.page(|p| p.selected.clone().unwrap());
    assert_eq!((sel.path.as_str(), sel.mode), (PAGE, DiffMode::Staged));
}

#[test]
fn stage_unstage_and_discard_send_their_requests() {
    let mut app = app();
    let mut ui = open(&mut app);
    // Nothing checked: the buttons do nothing.
    ui.data.clear_calls();
    ui.click("git-stage");
    assert!(ui.data.actions().is_empty());

    ui.check("worktree", LIST);
    ui.data.clear_calls();
    ui.click("git-stage");
    assert_eq!(
        ui.data.calls()[0],
        Call::Stage {
            paths: vec![LIST.into()],
            op: StageOp::Stage
        }
    );
    // The refresh moved it to the staged group; it stays checked.
    assert!(ui.data.calls().contains(&Call::Status));
    assert!(ui.drawn(&format!("change-row-staged-{LIST}")));
    assert!(!ui.drawn(&format!("change-row-worktree-{LIST}")));
    assert!(ui.page(|p| p.checked.contains(LIST)));

    ui.data.clear_calls();
    ui.click("git-unstage");
    assert_eq!(
        ui.data.calls()[0],
        Call::Stage {
            paths: vec![LIST.into()],
            op: StageOp::Unstage
        }
    );
    assert!(ui.drawn(&format!("change-row-worktree-{LIST}")));

    // Discard asks first; Cancel sends nothing.
    ui.data.clear_calls();
    ui.click("git-rollback");
    assert!(ui.drawn("git-question"));
    assert_eq!(
        ui.page(|p| p.question.clone().unwrap().message),
        "Discard local changes in 1 file? This cannot be undone."
    );
    ui.click("git-question-cancel");
    assert!(!ui.drawn("git-question"));
    assert!(ui.data.actions().is_empty());
    ui.click("git-rollback");
    ui.click("git-question-ok");
    assert_eq!(
        ui.data.calls()[0],
        Call::Stage {
            paths: vec![LIST.into()],
            op: StageOp::Discard
        }
    );
    assert!(!ui.drawn(&format!("change-row-worktree-{LIST}")));
    assert_eq!(
        ui.last_console(),
        (
            "git discard".into(),
            ConsoleStatus::Ok,
            format!("Discarded changes in 1 file:\n  {LIST}")
        )
    );
}

#[test]
fn the_row_buttons_revert_and_delete() {
    let mut app = app();
    let mut ui = open(&mut app);
    // Revert asks too (GF634).
    ui.data.clear_calls();
    ui.click(&format!("changes-revert-worktree-{VIEWER}"));
    assert!(ui.data.calls().is_empty());
    assert!(ui.page(|p| p.question.clone().unwrap().message.contains(VIEWER)));
    ui.click("git-question-ok");
    assert_eq!(
        ui.data.calls()[0],
        Call::Stage {
            paths: vec![VIEWER.into()],
            op: StageOp::Discard
        }
    );
    assert_eq!(
        ui.last_console(),
        (
            "git discard".into(),
            ConsoleStatus::Ok,
            format!("Reverted: {VIEWER}")
        )
    );
    // Delete asks, then removes.
    ui.data.clear_calls();
    ui.click(&format!("changes-delete-untracked-{POLL}"));
    assert_eq!(
        ui.page(|p| p.question.clone().unwrap().message),
        format!("Delete {POLL} from disk? This cannot be undone.")
    );
    ui.click("git-question-ok");
    assert_eq!(
        ui.data.calls()[0],
        Call::Stage {
            paths: vec![POLL.into()],
            op: StageOp::Remove
        }
    );
    assert!(!ui.drawn(&format!("change-row-untracked-{POLL}")));
    assert_eq!(
        ui.last_console(),
        (
            "git remove".into(),
            ConsoleStatus::Ok,
            format!("Deleted untracked file: {POLL}")
        )
    );
}

#[test]
fn the_commit_gate() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.clear_calls();
    // No file, no message: Commit is inert.
    ui.click("commit-button");
    assert!(ui.data.actions().is_empty());
    ui.check("worktree", LIST);
    ui.click("commit-button");
    assert!(ui.data.actions().is_empty(), "a blank message can't commit");
    assert!(ui.page(|p| !p.commit_box.can_commit(false, p.checked.len())));
    // A message: ⌘⏎ commits the checked file with it.
    ui.click("commit-message");
    ui.type_text("fix: the list's keys");
    assert_eq!(
        ui.page(|p| p.commit_box.message().to_owned()),
        "fix: the list's keys"
    );
    ui.data.clear_calls();
    ui.keys("cmd-enter");
    assert_eq!(
        ui.data.calls()[0],
        Call::Commit {
            message: "fix: the list's keys".into(),
            stage_paths: vec![LIST.into()]
        }
    );
    assert!(ui.data.calls().contains(&Call::ClearDraft));
    let (command, status, output) = ui.last_console();
    assert_eq!(
        (command.as_str(), status),
        ("git commit", ConsoleStatus::Ok)
    );
    assert_eq!(output, "[abc1231] fix: the list's keys");
    // The box and the checks empty; the file is gone from the list.
    assert!(ui.page(|p| p.checked.is_empty() && p.commit_box.message().is_empty()));
    assert!(!ui.drawn(&format!("change-row-worktree-{LIST}")));
    assert_eq!(ui.page(|p| p.ahead()), 3.);
}

#[test]
fn a_failed_commit_shows_its_first_line_in_the_box() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.fail(
        "commit",
        "git commit exited 1: husky - pre-commit hook failed\nlint: 3 errors",
    );
    ui.check("staged", "lib/server/git.ts");
    ui.click("commit-message");
    ui.type_text("wip");
    ui.click("commit-button");
    assert!(ui.drawn("commit-error"));
    assert_eq!(
        ui.page(|p| p.commit_box.error.clone()),
        Some("husky - pre-commit hook failed".into())
    );
    // The console has the whole text, the prefix stripped.
    assert_eq!(
        ui.last_console(),
        (
            "git commit".into(),
            ConsoleStatus::Error,
            "husky - pre-commit hook failed\nlint: 3 errors".into()
        )
    );
    assert!(ui.page(|p| p.console.open));
    // The message stays for another try.
    assert_eq!(ui.page(|p| p.commit_box.message().to_owned()), "wip");
}

#[test]
fn the_draft_persists() {
    let mut app = app();
    let data = FixtureGitData::demo();
    data.set_draft(Some("feat: half-written"));
    let prefix = CommitPrefixConfig {
        enabled: true,
        branch_pattern: "feat/{ticket}-{slug}".into(),
        template: "feat #{ticket} - ".into(),
    };
    let mut ui = open_with(&mut app, data, Some(prefix));
    // The saved draft wins over the prefix.
    assert_eq!(
        ui.page(|p| p.commit_box.message().to_owned()),
        "feat: half-written"
    );
    // Generate: the message (prefixed) goes in and is saved.
    ui.check("staged", "lib/server/git.ts");
    ui.data.clear_calls();
    ui.click("commit-generate");
    let generated =
        "feat #4715 - feat: add the sessions search filter\n\nFilter the list by title and branch.";
    assert_eq!(
        ui.data.actions(),
        vec![
            Call::CommitMessage {
                paths: vec!["lib/server/git.ts".into()]
            },
            Call::SaveDraft {
                message: generated.into()
            }
        ]
    );
    assert_eq!(ui.page(|p| p.commit_box.message().to_owned()), generated);
    assert_eq!(ui.data.repo().draft.as_deref(), Some(generated));
    // The next mount reads it back.
    ui.remount();
    assert!(ui.data.calls().contains(&Call::GetDraft));
    assert_eq!(ui.page(|p| p.commit_box.message().to_owned()), generated);
}

#[test]
fn with_no_draft_the_box_starts_with_the_prefix() {
    let mut app = app();
    let prefix = CommitPrefixConfig {
        enabled: true,
        branch_pattern: "feat/{ticket}-{slug}".into(),
        template: "feat #{ticket} - ".into(),
    };
    let mut ui = open_with(&mut app, FixtureGitData::demo(), Some(prefix));
    assert_eq!(
        ui.page(|p| p.commit_box.message().to_owned()),
        "feat #4715 - "
    );
}

/// The chip closes its own popover (the TS outside-click `ref` wraps the
/// chip too, BranchSwitcher.tsx:447); a press elsewhere closes it as well.
#[test]
fn the_chip_closes_its_popover_and_so_does_a_press_outside() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("branch-switcher-button");
    assert!(ui.drawn("branch-switcher-popover"));
    ui.click("branch-switcher-button");
    assert!(
        !ui.drawn("branch-switcher-popover"),
        "the chip toggles it shut"
    );
    ui.click("branch-switcher-button");
    assert!(ui.drawn("branch-switcher-popover"), "and open again");
    ui.click("changes-list");
    assert!(!ui.drawn("branch-switcher-popover"), "a press outside");
    ui.click("branch-switcher-button");
    assert!(
        ui.drawn("branch-switcher-popover"),
        "the next chip click opens"
    );
}

#[test]
fn checkout_from_the_switcher() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.clear_calls();
    ui.click("branch-switcher-button");
    assert_eq!(ui.data.actions(), vec![Call::Branches]);
    assert!(ui.drawn("branch-switcher-popover"));
    assert!(ui.drawn("branch-row-local-feat/4715-add-search-filter"));
    assert!(ui.drawn("branch-row-local-main"));
    assert!(ui.drawn("branch-row-remote-origin/main"));
    // GF292: the upstream's own tooltip, not the row's.
    let (name, up) = ui.page(|p| {
        let mut local = p.branches.branches.iter().filter(|b| b.is_local());
        local
            .find_map(|b| Some((b.name.clone(), b.upstream.clone()?)))
            .expect("an upstream")
    });
    let sel: &'static str = format!("branch-upstream-{name}").leak();
    let at = ui.cx.debug_bounds(sel).unwrap().center();
    ui.cx.simulate_mouse_move(at, None, Modifiers::none());
    ui.settle();
    ui.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(600));
    ui.settle();
    assert!(ui.drawn(&format!("tooltip: tracks {up}")));
    ui.data.clear_calls();
    ui.click("branch-row-local-main");
    assert_eq!(
        ui.data.calls()[0],
        Call::Checkout {
            name: "main".into(),
            create: false,
            start_point: None
        }
    );
    assert!(!ui.drawn("branch-switcher-popover"));
    assert_eq!(ui.page(|p| p.branch_label()), Some("main".into()));
    assert_eq!(
        ui.last_console(),
        (
            "git checkout main".into(),
            ConsoleStatus::Ok,
            "Switched to branch 'main'".into()
        )
    );
}

#[test]
fn the_switcher_filters_and_creates_a_branch() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("branch-switcher-button");
    ui.type_text("fix");
    assert!(ui.drawn("branch-row-local-fix/4702-diff-scroll"));
    assert!(!ui.drawn("branch-row-local-main"));
    ui.click("branch-switcher-new");
    assert!(ui.drawn("git-prompt"));
    ui.type_text("feat/4720-new");
    ui.data.clear_calls();
    ui.click("git-prompt-ok");
    assert_eq!(
        ui.data.calls()[0],
        Call::Checkout {
            name: "feat/4720-new".into(),
            create: true,
            start_point: None
        }
    );
    assert_eq!(
        ui.last_console(),
        (
            "git checkout -b feat/4720-new".into(),
            ConsoleStatus::Ok,
            "Created and switched to 'feat/4720-new'".into()
        )
    );
}

#[test]
fn a_failed_checkout_shows_in_the_popover() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.fail(
        "checkout",
        "git checkout exited 1: error: Your local changes would be overwritten by checkout:\n\tlib/server/git.ts",
    );
    ui.click("branch-switcher-button");
    ui.click("branch-row-local-main");
    assert!(ui.drawn("branch-switcher-popover"));
    assert!(ui.drawn("branch-switcher-action-error"));
    assert_eq!(
        ui.page(|p| p.branches.action_error.clone()),
        Some("error: Your local changes would be overwritten by checkout:".into())
    );
}

#[test]
fn an_error_shows_as_in_ts() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.fail(
        "remote",
        "git fetch exited 128: fatal: 'origin' does not appear to be a git repository\nfatal: Could not read from remote repository.",
    );
    ui.click("git-fetch");
    assert_eq!(
        ui.data.actions().last(),
        Some(&Call::Remote {
            op: RemoteOp::Fetch
        })
    );
    // The banner: the raw message's first line.
    assert!(ui.drawn("git-banner"));
    assert_eq!(
        ui.page(|p| p.banner().map(str::to_owned)),
        Some("git fetch exited 128: fatal: 'origin' does not appear to be a git repository".into())
    );
    // The console: the prefix stripped, opened on the error.
    assert_eq!(
        ui.last_console(),
        (
            "git fetch".into(),
            ConsoleStatus::Error,
            "fatal: 'origin' does not appear to be a git repository\nfatal: Could not read from remote repository.".into()
        )
    );
    assert!(ui.page(|p| p.console.open));
    // "View in console →" is U12b's console.
    ui.click("git-banner-console");
    assert!(ui.events.lock().unwrap().contains(&GitEvent::ShowConsole));
    // The status error wins the banner.
    ui.data.fail("status", "HTTP 500");
    ui.click("git-refresh");
    assert_eq!(
        ui.page(|p| p.banner().map(str::to_owned)),
        Some("HTTP 500".into())
    );
    // The last good status stays on screen.
    assert!(ui.drawn("changes-list"));
}

/// Not TS (GF998): the wait is said and can be ended.
#[test]
fn a_commit_waiting_for_a_signature_can_be_cancelled() {
    let mut app = app();
    let data = FixtureGitData::demo();
    let mut status = data.repo().status;
    status.more.signing = Some("gpg".into());
    data.set_status(status);
    let mut ui = open_with(&mut app, data, None);
    assert!(ui.drawn("git-signing"));
    ui.click("git-signing-cancel");
    assert!(ui.data.actions().contains(&Call::CancelSigning));
}

#[test]
fn an_open_merge_shows_continue_and_abort() {
    // Not TS (GF729): also when no file is listed.
    let mut app = app();
    let data = FixtureGitData::demo();
    let mut status = data.repo().status;
    status.files.clear();
    status.operation = Some("merge".into());
    data.set_status(status);
    let mut ui = open_with(&mut app, data, None);
    assert!(ui.drawn("git-operation"));
    ui.click("git-operation-abort");
    assert!(ui.drawn("git-question"));
    ui.click("git-question-cancel");
    ui.click("git-operation-continue");
    assert!(matches!(
        ui.data.actions().last(),
        Some(Call::Shell { command }) if command == "git -c core.editor=true merge --continue"
    ));
}

#[test]
fn push_and_pull_ask_first() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("git-push");
    assert_eq!(
        ui.page(|p| p.question.clone().unwrap().message),
        "Push feat/4715-add-search-filter (2 commits ahead) to remote?"
    );
    ui.data.clear_calls();
    ui.click("git-question-ok");
    assert_eq!(ui.data.calls()[0], Call::Remote { op: RemoteOp::Push });
    assert!(!ui.drawn("push-badge"));
    ui.click("git-pull");
    assert_eq!(
        ui.page(|p| p.question.clone().unwrap().message),
        "Pull --ff-only into feat/4715-add-search-filter? This aborts on non-fast-forward."
    );
    ui.click("git-question-ok");
    assert!(!ui.drawn("pull-badge"));
    // Pull + resolve refuses on a dirty tree.
    ui.click("pull-with-claude-button");
    assert_eq!(
        ui.page(|p| p.op_error.clone()),
        Some(claudius_git::page::PULL_REFUSED.into())
    );
}

#[test]
fn the_chat_link_and_a_conflict_navigate() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("git-chat-link");
    assert_eq!(
        ui.events.lock().unwrap().last(),
        Some(&GitEvent::Navigate("/".into()))
    );
    // A merge conflict offers a new chat with the resolve prompt.
    ui.data.conflict_with(&["lib/server/git.ts"]);
    ui.click("branch-switcher-button");
    ui.click("branch-actions-local-main");
    assert!(ui.drawn("branch-menu-local-main"));
    let merge = ui.page(|p| {
        let b = p.branches.branch_for_key("local:main").unwrap().clone();
        claudius_git::branches::actions_for(&b, p.branch_label().as_deref())
            .iter()
            .position(|i| i.label == "Merge 'main' into 'feat/4715-add-search-filter'")
            .unwrap()
    });
    ui.click(&format!("branch-menu-item-{merge}"));
    assert_eq!(
        ui.page(|p| p.question.clone().unwrap().message),
        "Open Claude Code to resolve 1 merge conflict?"
    );
    ui.click("git-question-ok");
    let url = match ui.events.lock().unwrap().last() {
        Some(GitEvent::Navigate(u)) => u.clone(),
        other => panic!("{other:?}"),
    };
    assert!(url.starts_with("/?new=1&prompt=I%20just%20ran%20%60git%20merge%20main%60"));
    assert_eq!(
        ui.page(|p| p.branches.action_error.clone()),
        Some("1 conflict during merge".into())
    );
}

#[test]
fn the_status_polls_and_stops_when_unmounted() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.clear_calls();
    ui.cx.executor().advance_clock(Duration::from_millis(3_900));
    ui.settle();
    assert!(!ui.data.calls().contains(&Call::Status));
    ui.cx.executor().advance_clock(Duration::from_millis(200));
    ui.settle();
    assert_eq!(ui.data.calls(), vec![Call::Status]);
    // Unmounted (the route left): no more polls.
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(None, ThemeName::Dark, cx)));
    ui.settle();
    ui.data.clear_calls();
    ui.cx
        .executor()
        .advance_clock(Duration::from_millis(20_000));
    ui.settle();
    assert!(ui.data.calls().is_empty());
    assert!(ui.drawn("git-empty"));
}

#[test]
fn group_by_directory_draws_the_folders() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("changes-view-options");
    ui.click("changes-group-by-directory");
    assert!(ui.page(|p| p.group_by_directory));
    assert!(ui.drawn("changes-dir-worktree-components/git"));
    // The folder's checkbox checks every file under it.
    ui.click("changes-dir-check-worktree-components/git");
    assert!(ui.page(|p| p.checked.contains(LIST) && p.checked.contains(VIEWER)));
    // Collapsing it hides its rows.
    ui.click("changes-dir-worktree-components/git");
    assert!(!ui.drawn(&format!("change-row-worktree-{LIST}")));
}

/// The fixture, its `status` answers held until the test sends them.
struct Gated {
    inner: FixtureGitData,
    held: Mutex<Vec<oneshot::Sender<Result<GitStatusPayload, String>>>>,
}

impl GitData for Gated {
    fn status(&self, _ws: &str) -> GitFuture<GitStatusPayload> {
        let (tx, rx) = oneshot::channel();
        self.held.lock().unwrap().push(tx);
        async move { rx.await.unwrap_or_else(|_| Err("dropped".into())) }.boxed()
    }
    fn diff(&self, ws: &str, path: &str, mode: DiffMode) -> GitFuture<DiffPayload> {
        self.inner.diff(ws, path, mode)
    }
    fn stage(&self, ws: &str, paths: &[String], op: StageOp) -> GitFuture<()> {
        self.inner.stage(ws, paths, op)
    }
    fn commit(&self, ws: &str, message: &str, stage_paths: &[String]) -> GitFuture<CommitOk> {
        self.inner.commit(ws, message, stage_paths)
    }
    fn commit_message(&self, ws: &str, paths: &[String]) -> GitFuture<String> {
        self.inner.commit_message(ws, paths)
    }
    fn commit_draft(&self, ws: &str) -> GitFuture<String> {
        self.inner.commit_draft(ws)
    }
    fn save_commit_draft(&self, ws: &str, message: &str) -> GitFuture<()> {
        self.inner.save_commit_draft(ws, message)
    }
    fn clear_commit_draft(&self, ws: &str) -> GitFuture<()> {
        self.inner.clear_commit_draft(ws)
    }
    fn branches(&self, ws: &str) -> GitFuture<Vec<BranchInfo>> {
        self.inner.branches(ws)
    }
    fn checkout(
        &self,
        ws: &str,
        name: &str,
        create: bool,
        start_point: Option<&str>,
    ) -> GitFuture<()> {
        self.inner.checkout(ws, name, create, start_point)
    }
    fn rename_branch(&self, ws: &str, old_name: &str, new_name: &str) -> GitFuture<Option<String>> {
        self.inner.rename_branch(ws, old_name, new_name)
    }
    fn delete_branch(
        &self,
        ws: &str,
        name: &str,
        target: DeleteTarget,
    ) -> GitFuture<Option<String>> {
        self.inner.delete_branch(ws, name, target)
    }
    fn compare_branches(&self, ws: &str, base: &str, head: &str) -> GitFuture<Option<String>> {
        self.inner.compare_branches(ws, base, head)
    }
    fn diff_with_worktree(&self, ws: &str, head: &str) -> GitFuture<Option<String>> {
        self.inner.diff_with_worktree(ws, head)
    }
    fn merge(&self, ws: &str, name: &str) -> MergeFuture {
        self.inner.merge(ws, name)
    }
    fn rebase(&self, ws: &str, onto: &str, checkout_branch: Option<&str>) -> MergeFuture {
        self.inner.rebase(ws, onto, checkout_branch)
    }
    fn pull_merge(&self, ws: &str) -> MergeFuture {
        self.inner.pull_merge(ws)
    }
    fn remote(&self, ws: &str, op: RemoteOp) -> GitFuture<Option<String>> {
        self.inner.remote(ws, op)
    }
    fn pr_status(&self, ws: &str) -> BoxFuture<'static, claudius_git::types::PrStatusPayload> {
        self.inner.pr_status(ws)
    }
    fn read_file(&self, ws: &str, path: &str) -> GitFuture<FilePayload> {
        self.inner.read_file(ws, path)
    }
    fn save_file(&self, ws: &str, path: &str, text: &str) -> GitFuture<()> {
        self.inner.save_file(ws, path, text)
    }
    fn show(&self, ws: &str, path: &str, rev: &str) -> GitFuture<String> {
        self.inner.show(ws, path, rev)
    }
    fn shell(&self, ws: &str, command: &str) -> GitFuture<ShellOut> {
        self.inner.shell(ws, command)
    }
    fn reveal(&self, ws: &str, rel_path: &str) -> GitFuture<()> {
        self.inner.reveal(ws, rel_path)
    }
}

/// A request the unmounted page made answers after the remount: the new
/// page (whose tickets start again at 1) never hears it (useGitStatus's
/// `cancelled`).
#[test]
fn an_answer_for_an_unmounted_page_is_dropped() {
    let mut app = app();
    let fixture = FixtureGitData::demo();
    let fresh = futures::executor::block_on(fixture.status(WS)).expect("the demo status");
    let gated = Arc::new(Gated {
        inner: fixture.clone(),
        held: Mutex::default(),
    });
    let mut ui = open_over(&mut app, fixture, gated.clone(), None);
    assert_eq!(
        gated.held.lock().unwrap().len(),
        1,
        "the first status waits"
    );
    ui.remount();
    let mut held = std::mem::take(&mut *gated.held.lock().unwrap());
    assert_eq!(held.len(), 2, "the remount asked again");
    let new = held.pop().unwrap();
    let old = held.pop().unwrap();
    let mut stale = fresh.clone();
    stale.branch = Some("stale".into());
    old.send(Ok(stale)).unwrap();
    ui.settle();
    assert!(
        ui.page(|p| p.data.is_none()),
        "the old page's answer is dropped"
    );
    new.send(Ok(fresh)).unwrap();
    ui.settle();
    assert_eq!(
        ui.page(|p| p.branch_label()),
        Some("feat/4715-add-search-filter".into())
    );
}

#[test]
fn coming_back_to_the_page_opens_the_changes_list_at_the_top() {
    // U21p6f: the browser mounts a new `/git` page on a return, so the
    // changes list's `overflow-y-auto` box opens at the top and the
    // console's body is scrolled to its end by the mount's layout effect
    // (GitConsole.tsx:102-107). A page that stays keeps both offsets.
    let mut app = app();
    let data = FixtureGitData::demo();
    let mut status = data.repo().status;
    for i in 0..60 {
        let path = format!("notes/n{i:02}.md");
        status.files.push(GitFileChange::untracked(&path));
    }
    data.set_status(status);
    let mut ui = open_with(&mut app, data, None);
    let screen = ui.screen.clone();
    let offsets = |ui: &mut Ui| {
        ui.cx.read(|cx| {
            let s = screen.read(cx);
            (
                f32::from(s.changes_scroll().offset().y),
                f32::from(s.console_scroll().offset().y),
            )
        })
    };
    // The console open with more entries than its body shows.
    ui.click("git-console-toggle");
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    for i in 0..30 {
                        p.console
                            .push(format!("git log -{i}"), ConsoleStatus::Ok, "ok");
                    }
                    vec![]
                },
                cx,
            )
        })
    });
    ui.settle();
    let max = ui.cx.read(|cx| {
        let s = screen.read(cx);
        (
            f32::from(s.changes_scroll().max_offset().y),
            f32::from(s.console_scroll().max_offset().y),
        )
    });
    assert!(max.0 > 300. && max.1 > 100., "both scroll: {max:?}");
    // At the end of its entries, as the layout effect leaves it.
    assert_eq!(offsets(&mut ui).1, -max.1);
    // The reader scrolls both; the page's own frames keep them.
    ui.cx.update(|_, cx| {
        let s = screen.read(cx);
        s.changes_scroll().set_offset(point(px(0.), px(-300.)));
        s.console_scroll().set_offset(point(px(0.), px(-40.)));
    });
    ui.settle();
    assert_eq!(offsets(&mut ui), (-300., -40.));
    ui.click(&format!("change-row-worktree-{LIST}"));
    assert_eq!(
        offsets(&mut ui).0,
        -300.,
        "a selection keeps the list's offset"
    );
    // The route showing the same workspace's page again keeps the page.
    let s = screen.clone();
    ui.cx
        .update(|_, cx| s.update(cx, |s, cx| s.sync(Some(scope(None)), ThemeName::Dark, cx)));
    ui.settle();
    assert_eq!(offsets(&mut ui).0, -300., "the same page");
    // Leaving and coming back: a new page, at the top from its mount on,
    // before any frame (read in the update that mounts it: the test
    // context draws after an update, and a first frame whose list hasn't
    // loaded would clamp a kept offset to 0 by itself). The console's body
    // starts empty, and its first frame scrolls it to its end.
    let s = screen.clone();
    let at_mount = ui.cx.update(|_, cx| {
        s.update(cx, |s, cx| {
            s.sync(None, ThemeName::Dark, cx);
            s.sync(Some(scope(None)), ThemeName::Dark, cx);
            (
                f32::from(s.changes_scroll().offset().y),
                f32::from(s.console_scroll().offset().y),
            )
        })
    });
    assert_eq!(at_mount, (0., 0.), "at the mount");
    ui.settle();
    assert_eq!(offsets(&mut ui), (0., 0.), "after the new page's frames");
    let entries = ui.page(|p| p.console.entries.len());
    assert_eq!(entries, 0, "a new page's console is empty");
    // The new page's list scrolls, and keeps it.
    ui.cx.update(|_, cx| {
        screen
            .read(cx)
            .changes_scroll()
            .set_offset(point(px(0.), px(-200.)));
    });
    ui.settle();
    assert_eq!(offsets(&mut ui).0, -200.);
}

/// The same workspace renamed or moved by another client keeps its page and
/// what is picked on it.
#[test]
fn a_new_name_or_root_of_the_same_workspace_keeps_the_page() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.check("worktree", LIST);
    ui.click(&format!("change-row-worktree-{LIST}"));
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            let mut moved = scope(None);
            moved.name = "renamed".into();
            moved.root_path = "/tmp/moved".into();
            s.sync(Some(moved), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.scope().name, "renamed");
        assert_eq!(p.console.cwd.as_deref(), Some("/tmp/moved"));
        assert!(p.checked.contains(LIST));
        assert_eq!(p.selected.as_ref().unwrap().path, LIST);
    });
}

/// The page of another workspace's route, as the host's switch shows it.
fn second() -> Scope {
    let mut next = scope(None);
    next.id = "wks_7b41e05c92aa".into();
    next.name = "second".into();
    next.root_path = "/tmp/second".into();
    next
}

/// Starts `f` on the page with one file ticked and `typed` in the box, and
/// leaves for a page without Git before any answer.
fn start_and_leave(
    ui: &mut Ui,
    typed: &'static str,
    f: impl FnOnce(&mut GitPage) -> Vec<claudius_git::page::Out> + 'static,
) {
    ui.data.set_draft(None);
    ui.check("worktree", LIST);
    ui.data.clear_calls();
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.commit_box.set_message(typed);
                    f(p)
                },
                cx,
            );
            s.sync(None, ThemeName::Dark, cx);
        })
    });
    ui.settle();
}

/// The steps that reached git, in order, by name.
fn steps(ui: &Ui) -> Vec<&'static str> {
    let calls = ui.data.calls();
    let step = |c: &Call| match c {
        Call::CommitMessage { .. } => Some("generate"),
        Call::SaveDraft { .. } => Some("save"),
        Call::Commit { .. } => Some("commit"),
        Call::ClearDraft => Some("clear"),
        Call::Remote { op: RemoteOp::Push } => Some("push"),
        Call::Status | Call::PrStatus => Some("poll"),
        _ => None,
    };
    calls.iter().filter_map(step).collect()
}

/// Generate, Commit and Commit & Push end as they would have, and a page that
/// is gone asks for nothing else (GF169).
#[test]
fn what_was_started_ends_after_the_page_was_left() {
    let all = ["generate", "save", "commit", "clear", "push"];
    let mut app = app();
    let mut ui = open(&mut app);
    start_and_leave(&mut ui, "", |p| p.combo());
    assert_eq!(steps(&ui), all);

    let mut ui = open(&mut app);
    start_and_leave(&mut ui, "mine", |p| p.combo());
    assert_eq!(steps(&ui), all[2..]);
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(Some(scope(None)), ThemeName::Dark, cx)));
    ui.settle();
    assert_eq!(ui.page(|p| p.commit_box.message().to_owned()), "");

    let mut ui = open(&mut app);
    start_and_leave(&mut ui, "mine", |p| p.submit());
    assert_eq!(steps(&ui), all[2..4]);

    // Claude's message is there on the way back, over what was typed.
    let mut ui = open(&mut app);
    start_and_leave(&mut ui, "typed before", |p| p.generate());
    assert_eq!(steps(&ui), all[..2]);
    let saved = ui.data.calls().into_iter().find_map(|c| match c {
        Call::SaveDraft { message } => Some(message),
        _ => None,
    });
    ui.data.set_draft(saved.as_deref());
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(Some(scope(None)), ThemeName::Dark, cx)));
    ui.settle();
    assert_eq!(Some(ui.page(|p| p.commit_box.message().to_owned())), saved);
}

/// Stop ends it at the next step, and a failed push is said on the way back.
#[test]
fn a_left_commit_and_push_stops_and_fails_as_on_the_page() {
    let mut app = app();
    let mut ui = open(&mut app);
    start_and_leave(&mut ui, "", |p| {
        let mut outs = p.combo();
        outs.extend(p.combo());
        outs
    });
    assert_eq!(steps(&ui), ["generate"]);

    let mut ui = open(&mut app);
    ui.data.fail("remote", "no upstream");
    start_and_leave(&mut ui, "mine", |p| p.combo());
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(Some(scope(None)), ThemeName::Dark, cx)));
    ui.settle();
    let error = ui.page(|p| p.commit_box.error.clone()).unwrap_or_default();
    assert!(error.contains("push failed: no upstream"), "{error}");
}

/// A message whose commit is still running when the page is left: gone once
/// it lands, whether the page is back by then or not, and kept when it fails
/// (GF375).
#[test]
fn a_message_committed_after_the_page_was_left_does_not_come_back() {
    for (fails, back_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut app = app();
        let mut ui = open(&mut app);
        ui.check("worktree", LIST);
        if fails {
            ui.data.fail("commit", "hook failed");
        }
        let screen = ui.screen.clone();
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        p.commit_box.set_message("mine");
                        p.submit()
                    },
                    cx,
                );
                // The answer comes after this update.
                s.sync(Some(second()), ThemeName::Dark, cx);
                if back_first {
                    s.sync(Some(scope(None)), ThemeName::Dark, cx);
                }
            })
        });
        ui.settle();
        ui.cx.update(|_, cx| {
            screen.update(cx, |s, cx| s.sync(Some(scope(None)), ThemeName::Dark, cx))
        });
        ui.settle();
        let sent = |c: &Call| matches!(c, Call::Commit { message, .. } if message == "mine");
        assert!(ui.data.calls().iter().any(sent));
        let want = if fails { "mine" } else { "" };
        assert_eq!(
            ui.page(|p| p.commit_box.message().to_owned()),
            want,
            "fails: {fails}, back first: {back_first}"
        );
    }
}

/// The user's switch loads a new page in the TS, so nothing picked or shown
/// for the first repository is on the second's (GF192): not even a file both
/// have changed.
#[test]
fn active_workspace_switch_starts_an_empty_page_and_reads_the_new_repo() {
    use claudius_git::changes::GroupKey;
    let mut app = app();
    let mut ui = open(&mut app);
    ui.check("worktree", LIST);
    ui.click(&format!("change-row-worktree-{LIST}"));
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.toggle_group(GroupKey::Untracked);
                    p.toggle_dir_collapsed("worktree:components");
                    p.op_error = Some("previous error".into());
                    p.console.push("git log", ConsoleStatus::Ok, "first");
                    p.console_typed("git st");
                    p.commit_box.set_message("");
                    p.commit_box.error = Some("hook failed".into());
                    p.rollback_with_confirm(LIST);
                    p.combo()
                },
                cx,
            )
        })
    });
    ui.data.clear_calls();
    ui.data.set_draft(Some("second draft"));
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(Some(second()), ThemeName::Dark, cx);
            let p = s.page().unwrap();
            assert!(p.checked.is_empty() && p.selected.is_none());
        })
    });
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.scope().id, "wks_7b41e05c92aa");
        assert_eq!(p.console.cwd.as_deref(), Some("/tmp/second"));
        assert_eq!(p.commit_box.message(), "second draft");
        assert!(
            p.data
                .as_ref()
                .unwrap()
                .files
                .iter()
                .any(|f| f.path == LIST)
        );
        assert!(p.checked.is_empty(), "nothing ticked");
        assert_eq!(p.selected, None);
        assert_eq!(p.banner(), None);
        assert!(p.console.entries.is_empty());
        assert_eq!(p.console.prompt.input, "");
        assert!(p.collapsed_groups.is_empty() && p.collapsed_dirs.is_empty());
        assert!(p.question.is_none());
        assert_eq!(p.commit_box.combo_step, None);
        assert_eq!(p.commit_box.error, None);
        assert_eq!(p.busy, None);
    });
    assert!(!ui.drawn("git-question") && !ui.drawn("git-banner"));
    // The first page's chain and diff go no further.
    let calls = ui.data.actions();
    assert!(
        !calls.iter().any(|c| matches!(
            c,
            Call::Commit { .. } | Call::Diff { .. } | Call::SaveDraft { .. }
        )),
        "{calls:?}"
    );
    // Stage does nothing: no file is ticked.
    ui.data.clear_calls();
    ui.click("git-stage");
    assert!(ui.data.actions().is_empty());
}

/// What the screen itself holds goes too: a seam held at the switch doesn't
/// size the new page's panel, and the console prompt a command ran from
/// doesn't take the new page's focus.
#[test]
fn a_switch_drops_the_held_seam_and_the_prompt_s_focus() {
    let mut app = app();
    let mut ui = open(&mut app);
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.console.open = true;
                    p.console.prompt.running = true;
                    vec![]
                },
                cx,
            )
        })
    });
    ui.settle();
    let width = ui.page(|p| p.panel_width);
    let at = ui.cx.debug_bounds("git-panel-resizer").unwrap().center();
    ui.cx
        .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(Some(second()), ThemeName::Dark, cx)));
    ui.settle();
    ui.cx.simulate_mouse_move(
        at + point(px(80.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    ui.settle();
    assert_eq!(ui.page(|p| p.panel_width), width);
    ui.cx.simulate_mouse_up(
        at + point(px(80.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    ui.settle();
    // The page has the focus: its keys work, and typing isn't the prompt's.
    ui.keys("down");
    assert!(ui.page(|p| p.selected.is_some()));
    ui.type_text("x");
    assert_eq!(ui.page(|p| p.console.prompt.input.clone()), "");
}

impl Ui {
    fn enter(&mut self, down: bool) {
        let keystroke = Keystroke::parse("enter").unwrap();
        if down {
            self.cx.simulate_event(KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            });
        } else {
            self.cx.simulate_event(KeyUpEvent { keystroke });
        }
        self.settle();
    }

    fn question(&mut self) -> String {
        self.page(|p| {
            p.question
                .as_ref()
                .map(|q| q.message.clone())
                .unwrap_or_default()
        })
    }

    /// "Rollback?" open, and a branch delete refused behind it.
    fn two_questions(&mut self) {
        self.data.fail(
            "delete_branch",
            "error: the branch 'main' is not fully merged",
        );
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        p.branch_action(BranchAction::DeleteLocal("main".into()));
                        let outs = p.answer(true);
                        p.rollback_with_confirm(LIST);
                        outs
                    },
                    cx,
                )
            })
        });
        self.settle();
        assert!(self.drawn("git-question"));
        assert!(self.question().starts_with("Rollback "), "Rollback stays");
    }
}

/// The Enter that answers Rollback answers only that, held down or not; the
/// force delete takes a press of its own (GF203).
#[test]
fn an_enter_answers_one_question() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.two_questions();
    let deletes = |ui: &Ui| {
        ui.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Delete { .. }))
            .count()
    };
    assert_eq!(deletes(&ui), 1);
    ui.enter(true);
    assert!(ui.data.calls().contains(&Call::Stage {
        paths: vec![LIST.into()],
        op: StageOp::Discard,
    }));
    assert!(ui.question().starts_with("'main' is not fully merged."));
    // Its repeats while it is held, then its release.
    ui.enter(true);
    ui.enter(true);
    ui.enter(false);
    assert!(ui.drawn("git-question"), "still asked");
    assert_eq!(deletes(&ui), 1);
    ui.enter(true);
    ui.enter(false);
    assert!(!ui.drawn("git-question"));
    assert_eq!(deletes(&ui), 2);
}

/// Two questions, then the switch: both go with their workspace.
#[test]
fn a_switch_drops_the_waiting_question() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.two_questions();
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(Some(second()), ThemeName::Dark, cx)));
    ui.settle();
    assert!(!ui.drawn("git-question"));
    ui.click(&format!("change-row-worktree-{LIST}"));
    ui.keys("delete");
    assert!(ui.question().starts_with("Delete "));
    ui.click("git-question-cancel");
    assert!(!ui.drawn("git-question"), "nothing waited behind it");
}

/// GF480: on a row's checkbox, as on the web, the list's keys don't act on
/// the file; the arrows still walk the list.
#[test]
fn the_file_keys_do_nothing_on_a_checkbox() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click(&format!("change-row-worktree-{LIST}"));
    ui.check("worktree", LIST);
    let before = ui.page(|p| p.selected.clone());
    for key in ["delete", "backspace", "f4", "cmd-alt-z"] {
        ui.keys(key);
        assert!(ui.page(|p| p.question.is_none()), "{key}");
    }
    assert!(
        ui.events
            .lock()
            .unwrap()
            .iter()
            .all(|e| !matches!(e, GitEvent::Navigate(_)))
    );
    assert_eq!(ui.page(|p| p.selected.clone()), before);
    ui.keys("down");
    assert_ne!(ui.page(|p| p.selected.clone()), before);
}
