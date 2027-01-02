//! U12b's `GitPage` steps without GPUI: the editor's loads and save
//! (FileEditor.tsx), the console's runs (page.tsx `runConsoleCommand`), the
//! menu's actions and keys (ChangeContextMenu.tsx) and the file window
//! (GitFileWindow.tsx).

use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::console::{ConsoleStatus, Prompt};
use claudius_git::data::StageOp;
use claudius_git::fixture::file_payload;
use claudius_git::menu::MenuAction;
use claudius_git::page::{GitPage, Later, MenuKey, Out, Reply, Req, Scope, Then};
use claudius_git::types::{DiffPayload, GitFileChange, GitStatusPayload, ShellOut};
use serde_json::json;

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
        GitFileChange::new("gone.md", " ", "D"),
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

fn ticket(outs: &[Out], f: impl Fn(&Req) -> bool) -> u64 {
    let found: Vec<u64> = sends(outs)
        .into_iter()
        .filter(|(_, r)| f(r))
        .map(|(t, _)| t)
        .collect();
    assert_eq!(found.len(), 1, "one matching send in {outs:?}");
    found[0]
}

fn loaded() -> GitPage {
    let (mut p, outs) = GitPage::new(scope());
    let st = ticket(&outs, |r| *r == Req::Status);
    let dr = ticket(&outs, |r| *r == Req::GetDraft);
    p.reply(dr, Reply::Text(Ok(String::new())));
    p.reply(st, Reply::Status(Ok(status(files())), 5.));
    p
}

/// `b.ts` (worktree) selected, its file and old side answered.
fn editing() -> GitPage {
    let mut p = loaded();
    let outs = p.select_change(Some(DiffSelection::new("b.ts", DiffMode::Worktree)));
    let f = ticket(&outs, |r| matches!(r, Req::ReadFile { .. }));
    let o = ticket(&outs, |r| matches!(r, Req::Show { .. }));
    p.reply(f, Reply::File(Ok(file_payload("b.ts", "one\n"))));
    p.reply(o, Reply::Text(Ok("zero\n".into())));
    p
}

// ---- the editor ----------------------------------------------------------------

#[test]
fn an_editable_file_mounts_the_editor_a_deleted_one_doesnt() {
    // GitFileView.tsx:123 `canEdit = file != null && file.worktree !== "D"`.
    let mut p = loaded();
    let outs = p.select_change(Some(DiffSelection::new("gone.md", DiffMode::Worktree)));
    assert!(!p.can_edit());
    assert!(p.editor.is_none());
    assert_eq!(
        reqs(&outs),
        [Req::Diff {
            path: "gone.md".into(),
            mode: DiffMode::Worktree
        }]
    );
    // An untracked file: the file, no old side (unified only).
    let outs = p.select_change(Some(DiffSelection::new("c.txt", DiffMode::Untracked)));
    assert!(p.can_edit());
    assert_eq!(
        reqs(&outs)[0],
        Req::ReadFile {
            path: "c.txt".into()
        }
    );
    assert!(!reqs(&outs).iter().any(|r| matches!(r, Req::Show { .. })));
}

#[test]
fn an_older_load_is_dropped_after_a_switch() {
    // FileEditor.tsx:480 the read's AbortController.
    let mut p = loaded();
    let first = p.select_change(Some(DiffSelection::new("a.ts", DiffMode::Worktree)));
    let old = ticket(&first, |r| matches!(r, Req::ReadFile { .. }));
    let second = p.select_change(Some(DiffSelection::new("b.ts", DiffMode::Worktree)));
    let new = ticket(&second, |r| matches!(r, Req::ReadFile { .. }));
    p.reply(old, Reply::File(Ok(file_payload("a.ts", "stale"))));
    assert!(
        p.editor.as_ref().unwrap().loading,
        "a.ts's answer is dropped"
    );
    p.reply(new, Reply::File(Ok(file_payload("b.ts", "fresh"))));
    let e = p.editor.as_ref().unwrap();
    assert_eq!((e.path.as_str(), e.draft.as_str()), ("b.ts", "fresh"));
}

#[test]
fn a_save_writes_then_refreshes_and_flashes() {
    // FileEditor.tsx:633-653.
    let mut p = editing();
    assert!(p.editor_save().is_empty(), "nothing to save");
    p.editor_edit("one\ntwo\n");
    let outs = p.editor_save();
    let t = ticket(&outs, |r| {
        *r == Req::SaveFile {
            path: "b.ts".into(),
            text: "one\ntwo\n".into(),
        }
    });
    assert!(p.editor_save().is_empty(), "saving");
    let after = p.reply(t, Reply::Done(Ok(())));
    assert!(reqs(&after).contains(&Req::Status), "onSaved → refresh");
    let later = after
        .iter()
        .find_map(|o| match o {
            Out::After { ms, then } => Some((*ms, *then)),
            _ => None,
        })
        .expect("the flash's timer");
    assert_eq!(later.0, 1200.);
    assert!(p.editor.as_ref().unwrap().saved_flash);
    p.later(later.1);
    assert!(!p.editor.as_ref().unwrap().saved_flash);
}

#[test]
fn a_later_save_keeps_its_own_flash() {
    // Each save arms its own 1.2 s; the first one's timer can't end the
    // second's flash early.
    let mut p = editing();
    p.editor_edit("x");
    let t = ticket(&p.editor_save(), |r| matches!(r, Req::SaveFile { .. }));
    let first = p.reply(t, Reply::Done(Ok(())));
    p.editor_edit("y");
    let t = ticket(&p.editor_save(), |r| matches!(r, Req::SaveFile { .. }));
    p.reply(t, Reply::Done(Ok(())));
    let stale = first
        .into_iter()
        .find_map(|o| match o {
            Out::After { then, .. } => Some(then),
            _ => None,
        })
        .unwrap();
    assert!(matches!(stale, Later::SavedFlashOff(_)));
    p.later(stale);
    assert!(p.editor.as_ref().unwrap().saved_flash);
}

#[test]
fn a_failed_save_keeps_the_draft_and_does_not_refresh() {
    let mut p = editing();
    p.editor_edit("one\nmore\n");
    let t = ticket(&p.editor_save(), |r| matches!(r, Req::SaveFile { .. }));
    let after = p.reply(t, Reply::Done(Err("HTTP 403".into())));
    assert!(reqs(&after).is_empty());
    let e = p.editor.as_ref().unwrap();
    assert_eq!(e.error.as_deref(), Some("HTTP 403"));
    assert!(e.dirty());
}

#[test]
fn the_layout_toggle_reloads_only_the_old_side() {
    // FileEditor.tsx:512 the old side's effect on `[split, oldRef]`.
    let mut p = editing();
    p.editor_edit("kept");
    let outs = p.set_split_mode(false);
    assert!(reqs(&outs).is_empty(), "unified: no old side");
    assert!(p.editor.as_ref().unwrap().old_content.is_none());
    let outs = p.set_split_mode(true);
    assert_eq!(
        reqs(&outs),
        [Req::Show {
            path: "b.ts".into(),
            rev: String::new()
        }]
    );
    assert_eq!(p.editor.as_ref().unwrap().draft, "kept");
}

// ---- the console -------------------------------------------------------------

#[test]
fn a_typed_command_logs_its_answer_and_joins_the_history() {
    // GitConsole.tsx:146 + page.tsx:958.
    let mut p = loaded();
    p.console_typed("  git status ");
    let outs = p.console_submit();
    let t = ticket(&outs, |r| {
        *r == Req::Shell {
            command: "git status".into(),
        }
    });
    assert!(p.console.prompt.running);
    assert!(p.console_submit().is_empty(), "one run at a time");
    let after = p.reply(
        t,
        Reply::Shell(Ok(ShellOut {
            stdout: "## main\n".into(),
            stderr: String::new(),
            truncated: false,
            exit_code: Some(json!(0)),
            signal: None,
        })),
    );
    assert!(reqs(&after).is_empty(), "git status doesn't refresh");
    let e = p.console.last().unwrap();
    assert_eq!(
        (e.command.as_str(), e.status, e.output.as_str()),
        ("git status", ConsoleStatus::Ok, "## main")
    );
    assert_eq!(e.cwd.as_deref(), Some("/tmp/demo"));
    assert_eq!(
        p.console.prompt,
        Prompt {
            history: vec!["git status".into()],
            revision: p.console.prompt.revision,
            ..Prompt::default()
        }
    );
}

#[test]
fn a_mutating_command_refreshes_even_when_it_fails() {
    // page.tsx:1008 `finally { if (mutatesGit) await refresh(); }`.
    let mut p = loaded();
    p.console_typed("git push");
    let t = ticket(&p.console_submit(), |r| matches!(r, Req::Shell { .. }));
    let after = p.reply(t, Reply::Shell(Err("HTTP 500".into())));
    assert!(reqs(&after).contains(&Req::Status));
    assert_eq!(p.console.last().unwrap().status, ConsoleStatus::Error);
    assert!(p.console.open, "an error opens the console");
}

#[test]
fn the_prompt_waits_for_a_button_op() {
    // `promptDisabled={busy != null}`.
    let mut p = loaded();
    p.toggle_check("b.ts", true);
    let _ = p.run_stage(StageOp::Stage);
    assert!(p.busy.is_some());
    p.console_typed("ls");
    assert!(p.console_submit().is_empty());
}

// ---- the menu ------------------------------------------------------------------

#[test]
fn the_menu_opens_clamped_and_focuses_the_first_item() {
    // ChangeContextMenu.tsx:345-358.
    let mut p = loaded();
    p.open_menu("b.ts", DiffMode::Worktree, 2000., 2000., 1000., 800.);
    let m = p.menu.clone().unwrap();
    let h = claudius_git::menu::panel_height(&p.menu_items());
    assert_eq!((m.left, m.top), (1000. - 288. - 8., 800. - h - 8.));
    assert_eq!(m.focus, Some(0));
    p.open_menu("not-in-status", DiffMode::Worktree, 1., 1., 1000., 800.);
    assert_eq!(
        p.menu.as_ref().unwrap().file.path,
        "b.ts",
        "a stale path opens nothing"
    );
}

#[test]
fn the_items_call_the_page_actions() {
    // page.tsx:814-850 rowMenuActions.
    let mut p = loaded();
    let outs = p.menu_run(MenuAction::CommitFile("b.ts".into()));
    assert_eq!(outs, vec![Out::FocusCommit]);
    assert_eq!(p.checked.paths(), ["b.ts"]);
    let outs = p.menu_run(MenuAction::CopyPath("b.ts".into()));
    assert_eq!(outs, vec![Out::Clipboard("b.ts".into())]);
    let sel = DiffSelection::new("b.ts", DiffMode::Worktree);
    assert_eq!(
        p.menu_run(MenuAction::OpenInWindow(sel.clone())),
        vec![Out::OpenWindow(sel)]
    );
    assert_eq!(
        p.menu_run(MenuAction::JumpToSource("b.ts".into())),
        vec![Out::Navigate("/wks_1/files?path=b.ts".into())]
    );
    assert!(
        p.menu_run(MenuAction::JumpToSource("gone.md".into()))
            .is_empty()
    );
    let outs = p.menu_run(MenuAction::Reveal("b.ts".into()));
    let t = ticket(&outs, |r| {
        *r == Req::Reveal {
            path: "b.ts".into(),
        }
    });
    p.reply(t, Reply::Done(Err("Not found".into())));
    assert_eq!(p.op_error.as_deref(), Some("Not found"));
    let outs = p.menu_run(MenuAction::Shelve(GitFileChange::untracked("c.txt")));
    assert!(outs.is_empty());
    assert!(matches!(
        p.question.as_ref().map(|q| &q.then),
        Some(Then::Shelve(f)) if f.path == "c.txt"
    ));
    let outs = p.answer(true);
    assert_eq!(
        reqs(&outs),
        [Req::Shell {
            command:
                "git stash push --include-untracked -m 'Shelved c.txt' -- ':(top,literal)c.txt'"
                    .into()
        }]
    );
}

#[test]
fn a_patch_is_copied_or_saved_with_a_console_note() {
    // ChangeContextMenu.tsx:130-170.
    let mut p = loaded();
    let sel = DiffSelection::new("b.ts", DiffMode::Worktree);
    let t = ticket(&p.menu_run(MenuAction::CopyPatch(sel.clone())), |r| {
        matches!(r, Req::Diff { .. })
    });
    let outs = p.reply(
        t,
        Reply::Diff(Ok(DiffPayload {
            diff: "@@ -1 +1 @@\n-a\n+b".into(),
            binary: false,
        })),
    );
    assert_eq!(outs, vec![Out::Clipboard("@@ -1 +1 @@\n-a\n+b\n".into())]);
    assert_eq!(
        p.console.last().map(|e| (e.status, e.output.clone())),
        Some((
            ConsoleStatus::Info,
            "Copied unstaged changes in b.ts as a patch".into()
        ))
    );
    let t = ticket(&p.menu_run(MenuAction::CreatePatch(sel.clone())), |r| {
        matches!(r, Req::Diff { .. })
    });
    let outs = p.reply(
        t,
        Reply::Diff(Ok(DiffPayload {
            diff: "x\n".into(),
            binary: false,
        })),
    );
    assert_eq!(
        outs,
        vec![Out::SavePatch {
            file_name: "b.ts.patch".into(),
            text: "x\n".into(),
            done: "Saved b.ts.patch (unstaged changes in b.ts)".into(),
        }]
    );
    // It is saved once the file is written, not when it was asked for.
    let said = |p: &GitPage| p.console.last().map(|e| e.command.clone());
    assert_eq!(said(&p), Some("copy patch".into()));
    p.patch_saved("Saved it");
    assert_eq!(said(&p), Some("create patch".into()));
    let t = ticket(&p.menu_run(MenuAction::CopyPatch(sel)), |r| {
        matches!(r, Req::Diff { .. })
    });
    p.reply(t, Reply::Diff(Err("HTTP 500".into())));
    assert_eq!(p.op_error.as_deref(), Some("HTTP 500"));
}

#[test]
fn enter_runs_the_focused_item_and_closes() {
    // ChangeContextMenu.tsx:385 activate.
    let mut p = loaded();
    p.open_menu("b.ts", DiffMode::Worktree, 10., 10., 1000., 800.);
    // ↓ ↓: Rollback, Show Diff.
    p.menu_key(MenuKey::Down);
    p.menu_key(MenuKey::Down);
    let outs = p.menu_key(MenuKey::Enter);
    assert!(p.menu.is_none());
    assert_eq!(
        p.selected,
        Some(DiffSelection::new("b.ts", DiffMode::Worktree))
    );
    assert!(
        reqs(&outs)
            .iter()
            .any(|r| matches!(r, Req::ReadFile { .. }))
    );
}

// ---- the file window ---------------------------------------------------------

#[test]
fn the_window_picks_its_file_from_the_status() {
    // GitFileWindow.tsx: the path, the preferred mode if it applies.
    let (mut w, outs) = GitPage::new_window(scope(), "a.ts", Some(DiffMode::Staged));
    assert_eq!(reqs(&outs), [Req::Status], "no draft, no badge");
    let t = ticket(&outs, |r| *r == Req::Status);
    let outs = w.reply(t, Reply::Status(Ok(status(files())), 5.));
    assert_eq!(
        w.selected,
        Some(DiffSelection::new("a.ts", DiffMode::Staged))
    );
    assert!(reqs(&outs).contains(&Req::Diff {
        path: "a.ts".into(),
        mode: DiffMode::Staged
    }));
    // A mode the file doesn't have falls back to its default.
    let (mut w, outs) = GitPage::new_window(scope(), "b.ts", Some(DiffMode::Staged));
    let t = ticket(&outs, |r| *r == Req::Status);
    w.reply(t, Reply::Status(Ok(status(files())), 5.));
    assert_eq!(
        w.selected.as_ref().map(|s| s.mode),
        Some(DiffMode::Worktree)
    );
    // Once committed: nothing to show.
    let outs = w.refresh();
    let t = ticket(&outs, |r| *r == Req::Status);
    w.reply(t, Reply::Status(Ok(status(Vec::new())), 5.));
    assert!(w.window_target().is_none());
    assert!(w.selected.is_none());
}

// ---- unsaved text (GF366, GF369) -------------------------------------------------

fn path_and_draft(p: &GitPage) -> (&str, &str) {
    let e = p.editor.as_ref().expect("an editor");
    (&e.path, &e.draft)
}

fn new_status(p: &mut GitPage, files: Vec<GitFileChange>) {
    let outs = p.refresh();
    let t = ticket(&outs, |r| *r == Req::Status);
    p.reply(t, Reply::Status(Ok(status(files)), 5.));
}

#[test]
fn another_file_asks_before_it_replaces_unsaved_text() {
    let mut p = editing();
    p.editor_edit("mine");
    // A click and an arrow key.
    let click =
        |p: &mut GitPage| p.select_change(Some(DiffSelection::new("a.ts", DiffMode::Worktree)));
    let arrow = |p: &mut GitPage| p.step(true);
    for go in [&click as &dyn Fn(&mut GitPage) -> Vec<Out>, &arrow] {
        assert!(go(&mut p).is_empty());
        let q = p.question.as_ref().expect("a question");
        assert_eq!(q.message, "Discard unsaved changes to b.ts?");
        p.answer(false);
        assert_eq!(path_and_draft(&p), ("b.ts", "mine"));
        assert_eq!(p.selected.as_ref().unwrap().path, "b.ts");
    }
    click(&mut p);
    let outs = p.answer(true);
    assert!(reqs(&outs).contains(&Req::ReadFile {
        path: "a.ts".into()
    }));
    assert_eq!(p.editor.as_ref().unwrap().path, "a.ts");
    assert!(p.question.is_none());
}

#[test]
fn unsaved_text_stays_when_its_file_leaves_the_list() {
    let mut p = editing();
    p.editor_edit("mine");
    new_status(&mut p, vec![GitFileChange::new("a.ts", "M", "M")]);
    assert_eq!(path_and_draft(&p), ("b.ts", "mine"));
    assert!(p.editor_left());
    // It can still be saved: its change is listed again then.
    assert!(matches!(&reqs(&p.editor_save())[..],
        [Req::SaveFile { path, text }] if path == "b.ts" && text == "mine"));
    // Without unsaved text it goes, as before.
    let mut p = editing();
    new_status(&mut p, Vec::new());
    assert!(p.editor.is_none() && p.selected.is_none());
    // And so it does once the edits are discarded.
    let mut p = editing();
    p.editor_edit("mine");
    new_status(&mut p, Vec::new());
    p.editor_discard();
    assert!(p.editor.is_none() && p.selected.is_none());
}

#[test]
fn a_save_that_lands_after_a_switch_leaves_the_other_file_alone() {
    let mut p = editing();
    p.editor_edit("mine");
    let save = ticket(&p.editor_save(), |r| matches!(r, Req::SaveFile { .. }));
    p.select_change(Some(DiffSelection::new("a.ts", DiffMode::Worktree)));
    let outs = p.answer(true);
    let read = ticket(&outs, |r| matches!(r, Req::ReadFile { .. }));
    p.reply(read, Reply::File(Ok(file_payload("a.ts", "A\n"))));
    p.reply(save, Reply::Done(Ok(())));
    let e = p.editor.as_ref().unwrap();
    assert_eq!((e.path.as_str(), e.dirty()), ("a.ts", false));
}

#[test]
fn a_file_page_asks_once_for_another_path_and_when_it_closes() {
    let (mut p, outs) = GitPage::new_window(scope(), "b.ts", Some(DiffMode::Worktree));
    let st = ticket(&outs, |r| *r == Req::Status);
    let outs = p.reply(st, Reply::Status(Ok(status(files())), 5.));
    let read = ticket(&outs, |r| matches!(r, Req::ReadFile { .. }));
    p.reply(read, Reply::File(Ok(file_payload("b.ts", "one\n"))));
    assert!(!p.ask_close());
    p.editor_edit("mine");
    p.set_window_path("a.ts");
    assert!(p.question.is_some());
    p.answer(false);
    // The route still says so at each frame.
    p.set_window_path("a.ts");
    assert!(p.question.is_none());
    assert_eq!(path_and_draft(&p), ("b.ts", "mine"));
    assert!(p.ask_close());
    assert_eq!(p.answer(true), [Out::CloseWindow]);
    assert!(!p.ask_close());
}
