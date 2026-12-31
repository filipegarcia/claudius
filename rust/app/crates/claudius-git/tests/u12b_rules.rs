//! U12b's pure rules, one test per rule, each citing the TS it mirrors:
//! the context menu's items and their disabled rules
//! (components/git/ChangeContextMenu.tsx), the patch and shelve helpers
//! (app/[workspaceId]/git/page.tsx), the console's prompt, height and
//! entries (components/git/GitConsole.tsx, page.tsx), the editor's state
//! (components/git/FileEditor.tsx) and the stored toggles (U12f).

use claudius_git::changes::DiffMode;
use claudius_git::console::{
    CONSOLE_DEFAULT, Clock, Console, ConsoleEntry, ConsoleStatus, PROMPT_PLACEHOLDER,
    PROMPT_RUNNING, Prompt, console_height, copy_errors_text, copy_errors_title, format_time,
    mutates_git, shell_entry,
};
use claudius_git::data::request;
use claudius_git::editor::{
    FileEditor, READ_ONLY_DEFAULT, binary_caption, old_label, old_ref, save_title, shows_split,
    stripe_tooltip,
};
use claudius_git::fixture::file_payload;
use claudius_git::menu::{
    self, Entry, MenuAction, MenuItem, copy_patch_info, create_patch_info, files_url, flags,
    focusable, history_command, menu_items, panel_height, patch_leaf, patch_text, shelve_command,
    step_focus, submenu_origin,
};
use claudius_git::types::{DiffPayload, GitFileChange, ShellOut};
use claudius_git::view::Prefs;
use serde_json::json;

fn entries(items: &[MenuItem]) -> Vec<&Entry> {
    items
        .iter()
        .filter_map(|it| match it {
            MenuItem::Item(e) => Some(e),
            _ => None,
        })
        .collect()
}

fn entry<'a>(items: &'a [MenuItem], id: &str) -> &'a Entry {
    let sub = items.iter().find_map(|it| match it {
        MenuItem::Submenu { items, .. } => Some(items),
        _ => None,
    });
    entries(items)
        .into_iter()
        .chain(sub.map(|s| entries(s)).unwrap_or_default())
        .find(|e| e.test_id == id)
        .unwrap_or_else(|| panic!("no {id}"))
}

fn tracked() -> GitFileChange {
    GitFileChange::new("src/a.ts", " ", "M")
}

// ---- the menu --------------------------------------------------------------

#[test]
fn the_menu_lists_the_items_in_the_ts_order() {
    // ChangeContextMenu.tsx:199-342.
    let items = menu_items(&tracked(), DiffMode::Worktree, true, "Reveal in Finder");
    let ids: Vec<&str> = items
        .iter()
        .map(|it| match it {
            MenuItem::Item(e) => e.test_id,
            MenuItem::Separator => "-",
            MenuItem::Submenu { test_id, .. } => test_id,
        })
        .collect();
    assert_eq!(
        ids,
        [
            "change-menu-commit",
            "change-menu-rollback",
            "change-menu-show-diff",
            "change-menu-new-window",
            "change-menu-jump",
            "-",
            "change-menu-delete",
            "change-menu-add",
            "-",
            "change-menu-create-patch",
            "change-menu-copy-patch",
            "change-menu-shelve",
            "-",
            "change-menu-copy-path",
            "change-menu-reveal",
            "change-menu-refresh",
            "-",
            "change-menu-git",
        ]
    );
    assert_eq!(
        entry(&items, "change-menu-reveal").label,
        "Reveal in Finder"
    );
    assert_eq!(entry(&items, "change-menu-commit").label, "Commit File…");
}

#[test]
fn the_shortcut_hints_follow_the_platform() {
    // ChangeContextMenu.tsx:88 isMac, :207 / :250 / :291.
    let mac = menu_items(&tracked(), DiffMode::Worktree, true, "x");
    let other = menu_items(&tracked(), DiffMode::Worktree, false, "x");
    for (id, m, o) in [
        ("change-menu-rollback", "⌥⌘Z", "Ctrl+Alt+Z"),
        ("change-menu-delete", "⌫", "Del"),
        ("change-menu-copy-path", "⌘C", "Ctrl+C"),
        ("change-menu-jump", "F4", "F4"),
    ] {
        assert_eq!(entry(&mac, id).shortcut, Some(m), "{id}");
        assert_eq!(entry(&other, id).shortcut, Some(o), "{id}");
    }
}

#[test]
fn an_unversioned_row_has_no_rollback_or_history_but_can_be_added() {
    // ChangeContextMenu.tsx:122 `untracked = mode === "untracked"`.
    let f = GitFileChange::untracked("new.ts");
    let items = menu_items(&f, DiffMode::Untracked, true, "x");
    let rollback = entry(&items, "change-menu-rollback");
    assert!(rollback.disabled);
    assert_eq!(
        rollback.title,
        Some("Unversioned files have no HEAD version — use Delete")
    );
    let add = entry(&items, "change-menu-add");
    assert!(!add.disabled);
    assert_eq!(add.title, Some("git add"));
    let history = entry(&items, "change-menu-git-history");
    assert!(history.disabled);
    assert_eq!(history.title, Some("Unversioned — no history yet"));
    // Its Git › Add is on (an untracked file has unstaged content), its
    // Unstage off.
    assert!(!entry(&items, "change-menu-git-add").disabled);
    assert!(entry(&items, "change-menu-git-unstage").disabled);
    assert_eq!(
        shelve_command(&f),
        "git stash push --include-untracked -m 'Shelved new.ts' -- ':(top,literal)new.ts'"
    );
}

#[test]
fn a_tracked_row_is_already_under_version_control() {
    // ChangeContextMenu.tsx:255.
    let items = menu_items(&tracked(), DiffMode::Worktree, true, "x");
    let add = entry(&items, "change-menu-add");
    assert!(add.disabled);
    assert_eq!(add.title, Some("Already under version control"));
    assert!(!entry(&items, "change-menu-rollback").disabled);
    assert_eq!(entry(&items, "change-menu-rollback").title, None);
    assert_eq!(
        entry(&items, "change-menu-git-history").title,
        Some("git log --follow, in the console")
    );
}

#[test]
fn a_file_gone_from_disk_cant_be_jumped_to() {
    // ChangeContextMenu.tsx:125 `onDisk = file.worktree !== "D"`.
    let gone = GitFileChange::new("old.md", " ", "D");
    let jump = entry(
        &menu_items(&gone, DiffMode::Worktree, true, "x"),
        "change-menu-jump",
    )
    .clone();
    assert!(jump.disabled);
    assert_eq!(jump.title, Some("Deleted from disk"));
    assert!(!flags(&gone, DiffMode::Worktree).on_disk);
}

#[test]
fn git_add_and_unstage_follow_what_is_staged() {
    // ChangeContextMenu.tsx:123-124 hasStaged / hasUnstaged.
    let cases = [
        // (index, worktree, untracked, staged?, unstaged?)
        ("M", " ", false, true, false),
        (" ", "M", false, false, true),
        ("M", "M", false, true, true),
        ("A", "D", false, true, true),
        ("?", "?", true, false, true),
        // The `!== "?"` guards as the TS writes them (git never sends a
        // lone `?` outside `??`).
        ("?", " ", false, false, false),
        (" ", "?", false, false, false),
    ];
    for (index, worktree, untracked, staged, unstaged) in cases {
        let mut f = GitFileChange::new("a", index, worktree);
        f.untracked = untracked;
        let fl = flags(&f, DiffMode::Worktree);
        assert_eq!(
            (fl.has_staged, fl.has_unstaged),
            (staged, unstaged),
            "{index}{worktree}"
        );
        let items = menu_items(&f, DiffMode::Worktree, true, "x");
        assert_eq!(entry(&items, "change-menu-git-add").disabled, !unstaged);
        assert_eq!(entry(&items, "change-menu-git-unstage").disabled, !staged);
        assert_eq!(
            entry(&items, "change-menu-git-unstage").title,
            Some(if staged {
                "git restore --staged"
            } else {
                "Nothing staged"
            })
        );
    }
}

#[test]
fn the_actions_carry_the_row() {
    // The `actions.*` each item calls (ChangeContextMenu.tsx:199-342).
    let items = menu_items(&tracked(), DiffMode::Staged, true, "x");
    let sel = claudius_git::changes::DiffSelection::new("src/a.ts", DiffMode::Staged);
    assert_eq!(
        entry(&items, "change-menu-show-diff").action,
        MenuAction::ShowDiff(sel.clone())
    );
    assert_eq!(
        entry(&items, "change-menu-new-window").action,
        MenuAction::OpenInWindow(sel.clone())
    );
    assert_eq!(
        entry(&items, "change-menu-copy-patch").action,
        MenuAction::CopyPatch(sel)
    );
    assert_eq!(
        entry(&items, "change-menu-refresh").action,
        MenuAction::Refresh
    );
    assert_eq!(
        entry(&items, "change-menu-git-unstage").action,
        MenuAction::Unstage("src/a.ts".into())
    );
}

#[test]
fn the_keys_walk_the_enabled_items_and_wrap() {
    // ChangeContextMenu.tsx:406 focusableItems, :437-446.
    let items = menu_items(
        &GitFileChange::untracked("n"),
        DiffMode::Untracked,
        true,
        "x",
    );
    let list = focusable(&items);
    // Rollback (1) is disabled; separators never count; the trigger does.
    assert_eq!(list.first(), Some(&0));
    assert!(!list.contains(&1));
    assert!(!list.contains(&5));
    assert_eq!(list.last(), Some(&(items.len() - 1)));
    assert_eq!(step_focus(5, None, true), Some(0));
    assert_eq!(step_focus(5, None, false), Some(4));
    assert_eq!(step_focus(5, Some(4), true), Some(0));
    assert_eq!(step_focus(5, Some(0), false), Some(4));
    assert_eq!(step_focus(0, None, true), None);
}

#[test]
fn the_panel_is_as_tall_as_its_rows() {
    // `w-72 py-1 border`, rows `py-1` (24), separators `my-1 h-px` (9).
    let items = menu_items(&tracked(), DiffMode::Worktree, true, "x");
    assert_eq!(panel_height(&items), 10. + 14. * 24. + 4. * 9.);
    assert!(panel_height(&items) < menu::EST_HEIGHT);
    assert_eq!(menu::row_top(&items, 0), 5.);
    assert_eq!(menu::row_top(&items, 6), 5. + 5. * 24. + 9.);
}

#[test]
fn the_submenu_sits_beside_its_trigger_flipped_and_shifted() {
    // ChangeContextMenu.tsx:576-586: `left-full -mt-1`, `right-full` past
    // the edge, `top: -shiftUp`.
    assert_eq!(
        submenu_origin(100., 50., 400., 90., 1440., 900.),
        (387., 446.)
    );
    // Past the right edge: to the left of the panel.
    assert_eq!(
        submenu_origin(1000., 50., 400., 90., 1440., 900.),
        (713., 446.)
    );
    // Past the bottom: up to 8 px from it.
    assert_eq!(
        submenu_origin(100., 400., 400., 90., 1440., 900.),
        (387., 796.)
    );
    assert_eq!(
        submenu_origin(100., 450., 400., 90., 1440., 900.),
        (387., 802.)
    );
}

#[test]
fn a_patch_is_the_diff_with_a_final_newline() {
    // ChangeContextMenu.tsx:139-141 fetchPatch.
    let p = |diff: &str, binary| DiffPayload {
        diff: diff.into(),
        binary,
    };
    assert_eq!(
        patch_text("a.png", DiffMode::Worktree, &p("", true)),
        Err("a.png is binary — no text patch to export".into())
    );
    assert_eq!(
        patch_text("a.ts", DiffMode::Staged, &p("", false)),
        Err("No staged changes in a.ts".into())
    );
    assert_eq!(
        patch_text("a.ts", DiffMode::Untracked, &p("", false)),
        Err("No new-file changes in a.ts".into())
    );
    assert_eq!(
        patch_text("a.ts", DiffMode::Worktree, &p("@@ x", false)),
        Ok("@@ x\n".into())
    );
    assert_eq!(
        patch_text("a.ts", DiffMode::Worktree, &p("@@ x\n", false)),
        Ok("@@ x\n".into())
    );
}

#[test]
fn the_patch_file_and_console_lines_name_the_file() {
    // ChangeContextMenu.tsx:153-170.
    assert_eq!(patch_leaf("src/dir/a.ts"), "a.ts");
    assert_eq!(patch_leaf("vendor/sub///"), "sub");
    assert_eq!(patch_leaf("/"), "changes");
    assert_eq!(patch_leaf(""), "changes");
    assert_eq!(
        create_patch_info("src/a.ts", DiffMode::Worktree),
        "Saved a.ts.patch (unstaged changes in src/a.ts)"
    );
    assert_eq!(
        copy_patch_info("src/a.ts", DiffMode::Staged),
        "Copied staged changes in src/a.ts as a patch"
    );
}

#[test]
fn history_and_jump_quote_and_encode_the_path() {
    // page.tsx:846 showHistory, :811 jumpToSource.
    assert_eq!(
        history_command("it's.ts"),
        "git log --follow -n 200 --date=short --format='%h  %ad  %<(18,trunc)%an  %s' -- ':(top,literal)it'\\''s.ts'"
    );
    assert_eq!(
        files_url("ws1", "app/[id]/page tsx"),
        "/ws1/files?path=app%2F%5Bid%5D%2Fpage%20tsx"
    );
    assert_eq!(
        shelve_command(&tracked()),
        "git stash push -m 'Shelved src/a.ts' -- ':(top,literal)src/a.ts'"
    );
}

/// `script`, run by a real shell in `dir`.
#[cfg(unix)]
fn shell(dir: &std::path::Path, script: &str) -> String {
    let mut cmd = std::process::Command::new("sh");
    cmd.args(["-c", script])
        .current_dir(dir)
        .stdin(std::process::Stdio::null());
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(out.status.success(), "{script}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// The command the menu runs, by a real shell in a real repository (GF1047).
#[cfg(unix)]
#[test]
fn shelving_a_staged_rename_brings_the_old_file_back() {
    let dir = tempfile::tempdir().unwrap();
    let sh = |script: &str| shell(dir.path(), script);
    sh("git init -q && printf '1\\n2\\n3\\n4\\n' > old && git add . && git commit -qm base");
    sh("git mv old \"new it's\" && echo 5 >> \"new it's\"");
    let mut f = GitFileChange::new("new it's", "R", "M");
    f.old_path = Some("old".into());
    sh(&shelve_command(&f));
    assert_eq!(
        sh("git status --porcelain; ls; cat old"),
        "old\n1\n2\n3\n4\n"
    );
    sh("git stash pop -q");
    assert_eq!(sh("cat \"new it's\""), "1\n2\n3\n4\n5\n");
}

/// In a workspace below the repository's top, and with a name that is also a
/// pattern: only the listed file is shelved, and its history shown (GF696,
/// GF1118).
#[cfg(unix)]
#[test]
fn shelve_and_history_take_the_listed_file() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    std::fs::create_dir(&app).unwrap();
    let top = |script: &str| shell(dir.path(), script);
    top(
        "git init -q && mkdir src app/src && echo 1 > src/a.txt && git add . && git commit -qm outer",
    );
    top(
        "echo 1 > app/src/a.txt; echo 1 > 'k[1].txt'; echo 1 > k1.txt; git add .; git commit -qm inner",
    );
    let all = "src/a.txt app/src/a.txt 'k[1].txt' k1.txt";
    top(&format!("for f in {all}; do echo 2 > \"$f\"; done"));
    for path in ["src/a.txt", "k[1].txt"] {
        shell(&app, &shelve_command(&GitFileChange::new(path, " ", "M")));
    }
    assert_eq!(
        top("git status --porcelain"),
        " M app/src/a.txt\n M k1.txt\n"
    );
    let log = shell(&app, &history_command("src/a.txt"));
    assert!(log.contains("outer") && !log.contains("inner"), "{log}");
}

// ---- the console -------------------------------------------------------------

#[test]
fn the_prompt_runs_the_trimmed_command_unless_busy() {
    // GitConsole.tsx:146 submitCommand.
    let mut p = Prompt::default();
    p.typed("   ");
    assert_eq!(p.begin(false), None, "empty");
    assert!(!p.can_submit(false));
    p.typed("  git status  ");
    assert!(p.can_submit(false));
    assert!(!p.can_submit(true), "promptDisabled");
    assert_eq!(p.begin(true), None);
    assert_eq!(p.begin(false), Some("git status".into()));
    assert!(p.running);
    assert_eq!(p.placeholder(), PROMPT_RUNNING);
    assert_eq!(p.begin(false), None, "already running");
    p.finished("git status");
    assert!(!p.running);
    assert_eq!(p.input, "");
    assert_eq!(p.placeholder(), PROMPT_PLACEHOLDER);
    // The history skips a repeat of the last command only.
    p.finished("git status");
    p.finished("ls");
    p.finished("git status");
    assert_eq!(p.history, ["git status", "ls", "git status"]);
}

#[test]
fn up_and_down_walk_the_history_and_bring_the_draft_back() {
    // GitConsole.tsx:175-197.
    let mut p = Prompt::default();
    assert!(!p.up(), "no history: the key is left alone");
    for c in ["one", "two", "three"] {
        p.finished(c);
    }
    p.typed("dra");
    assert!(!p.down(), "not in the history");
    assert!(p.up());
    assert_eq!((p.input.as_str(), p.history_index), ("three", Some(2)));
    p.up();
    p.up();
    p.up();
    assert_eq!(
        (p.input.as_str(), p.history_index),
        ("one", Some(0)),
        "stops at the oldest"
    );
    p.down();
    assert_eq!(p.input, "two");
    p.down();
    p.down();
    assert_eq!((p.input.as_str(), p.history_index), ("dra", None));
    // Typing leaves the recall.
    p.up();
    p.typed("three!");
    assert_eq!(p.history_index, None);
}

#[test]
fn the_console_height_is_clamped_and_defaults() {
    // page.tsx:235-242.
    assert_eq!(console_height(None), CONSOLE_DEFAULT);
    assert_eq!(console_height(Some("")), CONSOLE_DEFAULT);
    assert_eq!(console_height(Some("abc")), CONSOLE_DEFAULT);
    assert_eq!(console_height(Some("Infinity")), CONSOLE_DEFAULT);
    assert_eq!(console_height(Some("10")), 80.);
    assert_eq!(console_height(Some("9999")), 600.);
    assert_eq!(console_height(Some(" 250.5 ")), 250.5);
    assert_eq!(console_height(Some("0x100")), 256.);
}

#[test]
fn a_shell_answer_becomes_an_entry() {
    // page.tsx:984-1001.
    let out = |stdout: &str, stderr: &str, code: Option<serde_json::Value>| ShellOut {
        stdout: stdout.into(),
        stderr: stderr.into(),
        truncated: false,
        exit_code: code,
        signal: None,
    };
    assert_eq!(
        shell_entry(&out("a\n", "b\n\n", Some(json!(0)))),
        (ConsoleStatus::Ok, "a\n\nb".into())
    );
    assert_eq!(
        shell_entry(&out("", "", Some(json!(0)))),
        (ConsoleStatus::Ok, "(no output)".into())
    );
    assert_eq!(
        shell_entry(&out("", "", Some(json!(2)))),
        (ConsoleStatus::Error, "exit 2".into())
    );
    assert_eq!(
        shell_entry(&out("", "", None)),
        (ConsoleStatus::Error, "exit undefined".into())
    );
    let mut killed = out("partial", "", None);
    killed.signal = Some("SIGTERM".into());
    killed.truncated = true;
    assert_eq!(
        shell_entry(&killed),
        (
            ConsoleStatus::Error,
            "(timed out after 120s — killed by SIGTERM)\n(output truncated — ran past the 16 MB cap)\npartial"
                .into()
        )
    );
}

#[test]
fn only_a_mutating_git_subcommand_refreshes() {
    // page.tsx:966-968.
    assert!(mutates_git("git commit -m x"));
    assert!(mutates_git("git push"));
    assert!(!mutates_git("git status -sb"));
    assert!(!mutates_git("git"));
    assert!(!mutates_git("\"git\" merge x"));
    assert!(!mutates_git("ls && git commit"));
}

#[test]
fn the_entries_are_stamped_capped_and_counted() {
    // page.tsx:271-296 pushConsoleEntry.
    let mut c = Console {
        cwd: Some("/repo".into()),
        clock: Clock::fixed(1_000.),
        ..Console::default()
    };
    c.push(
        "git push",
        ConsoleStatus::Error,
        "git push exited 1: rejected\n",
    );
    let e = c.entries.last().unwrap().clone();
    assert_eq!(
        e,
        ConsoleEntry {
            timestamp: 1_000.,
            cwd: Some("/repo".into()),
            command: "git push".into(),
            status: ConsoleStatus::Error,
            output: "rejected".into(),
        }
    );
    assert!(c.open, "an error opens the console");
    for i in 0..250 {
        c.push(format!("c{i}"), ConsoleStatus::Info, "x");
    }
    assert_eq!(c.entries.len(), 200);
    assert_eq!(c.entries[0].command, "c50");
    assert_eq!(c.error_count(), 0);
}

#[test]
fn copy_errors_lists_each_error_with_its_time_and_cwd() {
    // GitConsole.tsx:208 copyErrors, :300 the title.
    let at = |status, command: &str, output: &str| ConsoleEntry {
        timestamp: 0.,
        cwd: Some("/r".into()),
        command: command.into(),
        status,
        output: output.into(),
    };
    let es = [
        at(ConsoleStatus::Ok, "ok", "fine"),
        at(ConsoleStatus::Error, "bad", "boom  \n"),
        at(ConsoleStatus::Error, "worse", ""),
    ];
    let t = format_time(0.);
    assert_eq!(
        copy_errors_text(&es),
        Some(format!("{t} [/r] bad\nboom\n\n{t} [/r] worse"))
    );
    assert_eq!(copy_errors_text(&es[..1]), None);
    assert_eq!(copy_errors_title(0), "Copy all errors (none yet)");
    assert_eq!(copy_errors_title(1), "Copy all 1 error to clipboard");
    assert_eq!(copy_errors_title(3), "Copy all 3 errors to clipboard");
}

// ---- the editor ----------------------------------------------------------------

#[test]
fn the_editor_loads_edits_saves_and_discards() {
    // FileEditor.tsx:488 load, :633 onSave, :661 onDiscard.
    let mut e = FileEditor::mount("a.ts", true, DiffMode::Worktree);
    assert!(e.loading && !e.can_save() && !e.dirty());
    e.loaded(Ok(file_payload("a.ts", "one\n")));
    assert!(!e.loading);
    assert_eq!(e.draft, "one\n");
    e.edit("one\ntwo\n");
    assert!(e.dirty() && e.can_save() && e.can_discard());
    let text = e.begin_save().unwrap();
    assert!(e.saving && !e.can_save() && !e.can_discard());
    assert_eq!(e.begin_save(), None, "one save at a time");
    assert!(e.saved(text, Ok(())));
    assert!(!e.dirty() && e.saved_flash);
    e.edit("three\n");
    e.begin_save();
    assert!(!e.saved("three\n".into(), Err("EACCES".into())));
    assert_eq!(e.error.as_deref(), Some("EACCES"));
    assert!(e.dirty(), "the edit stays");
    let rev = e.revision;
    e.discard();
    assert_eq!(e.draft, "one\ntwo\n");
    assert!(e.revision > rev, "the view copies the draft back");
}

#[test]
fn a_read_only_file_cant_be_edited_or_saved() {
    // FileEditor.tsx:494 `editable === false`, :636 the ⌘S gate.
    let mut e = FileEditor::mount("l.txt", false, DiffMode::Worktree);
    let mut p = file_payload("l.txt", "caf\u{e9}");
    p.editable = Some(false);
    e.loaded(Ok(p));
    assert!(e.read_only());
    assert_eq!(e.read_only_reason.as_deref(), Some(READ_ONLY_DEFAULT));
    e.edit("changed");
    assert_eq!(e.draft, "caf\u{e9}");
    assert_eq!(e.begin_save(), None);
    // The ⌘S gate checks `readOnly` itself, not only through `dirty`.
    e.draft = "changed".into();
    assert!(e.dirty());
    assert_eq!(e.begin_save(), None);
    assert!(!e.can_save());
    assert_eq!(
        save_title(false, true),
        "Read-only — saving would convert this file's encoding"
    );
    assert_eq!(save_title(true, true), "Binary file — can't be edited here");
    assert_eq!(save_title(false, false), "Save (⌘S)");
}

#[test]
fn a_binary_file_shows_its_size_instead() {
    // FileEditor.tsx:489 `binary`, BinaryFilePlaceholder.tsx.
    let mut e = FileEditor::mount("d/x.png", true, DiffMode::Worktree);
    let mut p = file_payload("d/x.png", "");
    p.binary = Some(true);
    p.size_bytes = 2048.;
    e.loaded(Ok(p));
    assert_eq!(e.binary_size, Some(2048.));
    assert_eq!(binary_caption(&e.path, e.binary_size), "x.png · 2.0 KB");
    assert_eq!(binary_caption("plain", None), "plain");
}

#[test]
fn a_failed_load_is_an_error_and_a_failed_old_side_is_empty() {
    // FileEditor.tsx:499 the read's catch, :522 the old side's.
    let mut e = FileEditor::mount("a.ts", true, DiffMode::Staged);
    e.loaded(Err("HTTP 404".into()));
    assert_eq!(e.error.as_deref(), Some("HTTP 404"));
    assert!(!e.loading && e.original.is_none() && !e.dirty());
    e.old_loaded(Err("fatal: bad object".into()));
    assert_eq!(e.old_content.as_deref(), Some(""));
}

#[test]
fn a_new_file_or_base_resets_what_it_must() {
    // FileEditor.tsx:438 the path's reset, :459 the split key's.
    let mut e = FileEditor::mount("a.ts", true, DiffMode::Worktree);
    e.loaded(Ok(file_payload("a.ts", "x")));
    e.old_loaded(Ok("old".into()));
    e.edit("y");
    e.resplit(true, DiffMode::Staged);
    assert_eq!(e.draft, "y", "a new base keeps the draft");
    assert!(e.old_content.is_none() && e.old_loading);
    e.resplit(true, DiffMode::Untracked);
    assert!(!e.old_loading, "no old side for a new file");
    e.switch("b.ts", true, DiffMode::Worktree);
    assert!(e.loading && e.draft.is_empty() && e.original.is_none() && e.old_loading);
    assert_eq!(old_ref(DiffMode::Staged), "HEAD");
    assert_eq!(old_ref(DiffMode::Worktree), "");
    assert_eq!(old_label(DiffMode::Staged), "HEAD");
    assert_eq!(old_label(DiffMode::Worktree), "index");
    assert!(shows_split(true, DiffMode::Staged));
    assert!(!shows_split(true, DiffMode::Untracked));
    assert!(!shows_split(false, DiffMode::Worktree));
}

#[test]
fn the_was_here_before_tip_caps_at_twelve_lines() {
    // FileEditor.tsx:1040.
    assert_eq!(stripe_tooltip(&[]), None);
    let few: Vec<String> = ["a", "b"].map(String::from).to_vec();
    assert_eq!(stripe_tooltip(&few), Some("Was here before:\na\nb".into()));
    let many: Vec<String> = (0..14).map(|i| i.to_string()).collect();
    let tip = stripe_tooltip(&many).unwrap();
    assert!(tip.ends_with("11\n…and 2 more lines"), "{tip}");
    let thirteen: Vec<String> = (0..13).map(|i| i.to_string()).collect();
    assert!(
        stripe_tooltip(&thirteen)
            .unwrap()
            .ends_with("…and 1 more line")
    );
}

// ---- the stored toggles (U12f) --------------------------------------------------

#[test]
fn the_toggles_read_as_the_ts_reads_them() {
    // page.tsx:161 groupByDirectory, :231 consoleOpen, :235 consoleHeight,
    // GitFileView.tsx:20 readSplitMode.
    let none = Prefs::read(|_| None);
    assert_eq!(
        (
            none.group_by_directory,
            none.console_open,
            none.console_height,
            none.split_mode
        ),
        (false, false, 200., true)
    );
    let store = |k: &str| {
        Some(
            match k {
                "claudius.git.groupByDirectory" => "1",
                "claudius.git.consoleOpen" => "true",
                "claudius.git.consoleHeight" => "320",
                "claudius.git.splitMode" => "yes",
                _ => return None,
            }
            .to_owned(),
        )
    };
    let p = Prefs::read(store);
    assert!(p.group_by_directory);
    assert!(!p.console_open, "only \"1\" is on");
    assert_eq!(p.console_height, 320.);
    assert!(!p.split_mode, "a stored value other than \"1\" is unified");
}

// ---- the requests (the TS fetches) ----------------------------------------

#[test]
fn the_editor_console_and_reveal_requests_are_the_ts_fetches() {
    let ws = "wks_1";
    let text = |r: &claudius_transport::Request| {
        String::from_utf8(r.body.clone().unwrap_or_default().to_vec()).unwrap()
    };
    // FileEditor.tsx:478: the file, `base=git` (the repo root).
    let r = request::read_file(ws, "a b/\u{fc}.ts");
    assert_eq!(
        (r.method.as_str(), r.url.as_str(), r.body.is_none()),
        (
            "GET",
            "/api/workspaces/wks_1/files?path=a%20b%2F%C3%BC.ts&base=git",
            true
        )
    );
    // FileEditor.tsx:600: PUT the draft as the body (a string body is
    // `text/plain;charset=UTF-8`).
    let r = request::save_file(ws, "src/x.ts", "one\ntwo\n");
    assert_eq!(
        (r.method.as_str(), r.url.as_str(), text(&r).as_str()),
        (
            "PUT",
            "/api/workspaces/wks_1/files?path=src%2Fx.ts&base=git",
            "one\ntwo\n"
        )
    );
    assert_eq!(
        r.headers,
        [(
            "Content-Type".to_owned(),
            "text/plain;charset=UTF-8".to_owned()
        )]
    );
    // FileEditor.tsx:522: the old side, `HEAD` or the index (`ref=`).
    assert_eq!(
        request::show(ws, "a&b.ts", "HEAD").url,
        "/api/workspaces/wks_1/git/show?path=a%26b.ts&ref=HEAD"
    );
    assert_eq!(
        request::show(ws, "a.ts", "").url,
        "/api/workspaces/wks_1/git/show?path=a.ts&ref="
    );
    // page.tsx:971 and ChangeContextMenu.tsx:185: JSON POSTs.
    let json = |r: claudius_transport::Request, url: &str, body: &str| {
        assert_eq!((r.method.as_str(), r.url.as_str()), ("POST", url));
        assert_eq!(text(&r), body);
        assert!(
            r.headers
                .iter()
                .any(|(k, v)| k == "Content-Type" && v == "application/json")
        );
    };
    json(
        request::shell(ws, "git status -sb"),
        "/api/workspaces/wks_1/shell",
        r#"{"command":"git status -sb"}"#,
    );
    json(
        request::reveal(ws, "lib/x.ts"),
        "/api/workspaces/wks_1/reveal",
        r#"{"relPath":"lib/x.ts"}"#,
    );
}
