//! The Git page's accessibility (U22k) through claudius-a11y's probe and
//! the keyboard, over the fixture: every control has the role, name,
//! description and state the React page gives it; the changes are options
//! the arrows walk from the moment the page shows (ChangesList.tsx:403);
//! Tab reaches the controls in the DOM's order and Enter or Space presses
//! them; a mouse press focuses a control, and a change row's the page
//! (U22j2). The arrows scroll the change they select into view (U22k2b),
//! and a row's hidden actions show while the keyboard focuses them
//! (U22k7). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Live, Role, Toggled, probe};
use claudius_git::changes::{DiffMode, DiffSelection, nav_order, reveal_offset};
use claudius_git::data::GitData;
use claudius_git::fixture::{Call, FixtureGitData};
use claudius_git::page::{GitPage, Scope};
use claudius_git::view::{GitEvent, GitScreen, SelectNext};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, ScrollDelta, ScrollEvent,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;

const WS: &str = "wks_3f2a9c81d0e4";
const PAGE: &str = "app/[workspaceId]/git/page.tsx";
const LIST: &str = "components/git/ChangesList.tsx";
const VIEWER: &str = "components/git/DiffViewer.tsx";
const POLL: &str = "lib/client/git-poll.ts";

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
        claudius_context_menu::init(cx);
    });
    cx
}

fn scope() -> Scope {
    Scope {
        id: WS.into(),
        name: "claudius".into(),
        root_path: "/Users/demo/src/claudius".into(),
        commit_prefix: None,
    }
}

fn open(app: &mut TestAppContext) -> Ui {
    open_with(app, FixtureGitData::demo())
}

fn open_with(app: &mut TestAppContext, data: FixtureGitData) -> Ui {
    probe::enable();
    let git: Arc<dyn GitData> = Arc::new(data.clone());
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
        screen.update(cx, |s, cx| s.sync(Some(scope()), ThemeName::Dark, cx));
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

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn row(mode: &str, path: &str) -> String {
    format!("change-row-{mode}-{path}")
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
        self.cx.debug_bounds(leak(selector)).is_some()
    }

    fn center(&mut self, selector: &str) -> gpui::Point<gpui::Pixels> {
        self.cx
            .debug_bounds(leak(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center()
    }

    fn click(&mut self, selector: &str) {
        let at = self.center(selector);
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    fn right_click(&mut self, selector: &str) {
        let at = self.center(selector);
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.settle();
    }

    fn keys(&mut self, keystrokes: &str) {
        self.cx.simulate_keystrokes(keystrokes);
        self.settle();
    }

    fn tab(&mut self, times: usize) {
        for _ in 0..times {
            self.keys("tab");
        }
    }

    /// A key's press and release (GPUI clicks on the release).
    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    /// The text fields drawn, top to bottom: role, name, text.
    fn fields(&mut self) -> Vec<(Option<Role>, String, String)> {
        self.cx.update(|window, _| {
            probe::fields(window)
                .iter()
                .map(|f| {
                    (
                        f.role(),
                        f.name().unwrap_or_default().to_owned(),
                        f.value().unwrap_or_default().to_owned(),
                    )
                })
                .collect()
        })
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    fn page<T>(&mut self, f: impl FnOnce(&GitPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn events(&self) -> Vec<GitEvent> {
        self.events.lock().unwrap().clone()
    }

    fn selected(&mut self) -> Option<(String, DiffMode)> {
        self.page(|p| p.selected.clone().map(|s| (s.path, s.mode)))
    }
}

/// A control: its role and name, focusable, with AccessKit's Click.
fn assert_control(s: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!(s.role(), Some(role), "{name}");
    assert_eq!(s.name(), Some(name));
    assert!(s.focusable() && s.clickable() && !s.disabled(), "{name}");
}

/// A `<button disabled>`: named, disabled, with no click, and not offered
/// to assistive technology as focusable (no Focus action, T07b2d6g),
/// though it keeps its focus handle to hold its place.
fn assert_disabled(s: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!(s.role(), Some(role), "{name}");
    assert_eq!(s.name(), Some(name));
    assert!(s.disabled() && !s.clickable(), "{name}");
    assert!(!s.focusable(), "{name}: a disabled control offers no Focus");
}

// ---- roles, names, descriptions, states ----------------------------------

#[test]
fn the_header_is_named_as_in_ts() {
    let mut app = app();
    let mut ui = open(&mut app);
    // page.tsx:1600 `<Link href="/">`.
    let chat = ui.find("git-chat-link");
    assert_control(&chat, Role::Link, "Chat");
    assert_eq!(chat.description(), None);
    // BranchSwitcher.tsx:448-453: the text, and the `title`.
    let chip = ui.find("branch-switcher-button");
    assert_control(&chip, Role::Button, "feat/4715-add-search-filter");
    assert_eq!(
        chip.description(),
        Some("Branch: feat/4715-add-search-filter · click to switch")
    );
    assert_eq!(chip.expanded(), None, "the TS button has no aria-expanded");
    // page.tsx:1636-1662 `<a href>`: its text (the label and the checks'
    // mark) and its `title`.
    let badge = ui.find("pr-badge");
    assert_control(&badge, Role::Link, "PR #4716 ✓");
    assert_eq!(
        badge.description(),
        Some("PR #4716 — feat: search filter for the sessions list · open · checks passing")
    );
    // page.tsx:1664-1784: the text (with the count pill's number), the
    // `title` as the description.
    for (id, name, title) in [
        ("git-fetch", "Fetch", "git fetch --all --prune"),
        ("git-pull", "Pull 1", "git pull --ff-only · 1 commit behind"),
        (
            "pull-with-claude-button",
            "Pull + resolve 1",
            "git pull (merge) · 1 commit behind. On conflicts, opens Claude Code to resolve.",
        ),
        ("git-push", "Push 2", "git push · 2 commits ahead"),
    ] {
        let b = ui.find(id);
        assert_control(&b, Role::Button, name);
        assert_eq!(b.description(), Some(title), "{id}");
    }
    // Nothing is checked: `disabled={… || checked.size === 0}`.
    for (id, name, title) in [
        ("git-stage", "Stage", "Stage selected"),
        ("git-unstage", "Unstage", "Unstage selected"),
        (
            "git-rollback",
            "Rollback",
            "Discard local changes (rollback)",
        ),
    ] {
        let b = ui.find(id);
        assert_disabled(&b, Role::Button, name);
        assert_eq!(b.description(), Some(title), "{id}");
    }
    // The icon button is named by its `title` (page.tsx:1779).
    let refresh = ui.find("git-refresh");
    assert_control(&refresh, Role::Button, "Refresh");
    assert_eq!(refresh.description(), None);
    // A checked file enables the three.
    ui.click(&format!("change-check-worktree-{LIST}"));
    for (id, name) in [
        ("git-stage", "Stage"),
        ("git-unstage", "Unstage"),
        ("git-rollback", "Rollback"),
    ] {
        assert_control(&ui.find(id), Role::Button, name);
    }
}

#[test]
fn the_changes_header_and_groups_are_named_as_in_ts() {
    let mut app = app();
    let mut ui = open(&mut app);
    // ChangesList.tsx:460-470.
    let all = ui.find("changes-select-all");
    assert_control(&all, Role::CheckBox, "Select all changes");
    assert_eq!(all.toggled(), Some(Toggled::False));
    ui.click(&format!("change-check-worktree-{LIST}"));
    assert_eq!(
        ui.find("changes-select-all").toggled(),
        Some(Toggled::Mixed),
        "`indeterminate`"
    );
    ui.click("changes-select-all");
    assert_eq!(ui.find("changes-select-all").toggled(), Some(Toggled::True));
    // ChangesList.tsx:482-487: `aria-label`, and the `title`.
    let refresh = ui.find("changes-refresh");
    assert_control(&refresh, Role::Button, "Refresh changes");
    assert_eq!(refresh.description(), Some("Refresh — re-run git status"));
    // ChangesList.tsx:674-685: the title and the count; no `aria-expanded`.
    for (id, name) in [
        ("changes-group-staged", "Staged 4"),
        ("changes-group-unstaged", "Changed 3"),
        ("changes-group-untracked", "Unversioned 2"),
    ] {
        let g = ui.find(id);
        assert_control(&g, Role::Button, name);
        assert_eq!(g.expanded(), None, "{id}");
    }
}

#[test]
fn the_view_options_are_a_menu_with_a_checkbox_item() {
    let mut app = app();
    let mut ui = open(&mut app);
    // ChangesList.tsx:571-577.
    let button = ui.find("changes-view-options");
    assert_control(&button, Role::Button, "View options");
    assert_eq!(button.expanded(), Some(false));
    ui.click("changes-view-options");
    assert_eq!(ui.find("changes-view-options").expanded(), Some(true));
    // ChangesList.tsx:587-609.
    let menu = ui.find("changes-view-options-menu");
    assert_eq!(menu.role(), Some(Role::Menu));
    assert_eq!(menu.name(), Some("View options"));
    let item = ui.find("changes-group-by-directory");
    assert_control(&item, Role::MenuItemCheckBox, "Directory");
    assert_eq!(item.toggled(), Some(Toggled::False));
    ui.click("changes-group-by-directory");
    ui.click("changes-view-options");
    assert_eq!(
        ui.find("changes-group-by-directory").toggled(),
        Some(Toggled::True)
    );
}

#[test]
fn a_change_is_an_option_with_its_checkbox_and_actions() {
    let mut app = app();
    let mut ui = open(&mut app);
    // The row (ChangesList.tsx:865-886): the path it shows, its `title`.
    let r = ui.find(&row("worktree", LIST));
    assert_control(&r, Role::ListBoxOption, LIST);
    assert_eq!(
        r.description(),
        Some(format!("{LIST}\nDouble-click to open in a new window").as_str())
    );
    assert_eq!(r.selected(), Some(false));
    ui.click(&row("worktree", LIST));
    assert_eq!(ui.find(&row("worktree", LIST)).selected(), Some(true));
    assert_eq!(ui.find(&row("staged", PAGE)).selected(), Some(false));
    // A rename is named by both paths, as the row shows them.
    assert_eq!(
        ui.find(&row("staged", "components/git/BranchPicker.tsx"))
            .name(),
        Some("components/git/BranchSwitcher.tsx → components/git/BranchPicker.tsx")
    );
    // ChangesList.tsx:857-863.
    let check = ui.find(&format!("change-check-worktree-{LIST}"));
    assert_control(&check, Role::CheckBox, &format!("Include {LIST} in commit"));
    assert_eq!(check.toggled(), Some(Toggled::False));
    ui.click(&format!("change-check-worktree-{LIST}"));
    assert_eq!(
        ui.find(&format!("change-check-worktree-{LIST}")).toggled(),
        Some(Toggled::True)
    );
    // ChangesList.tsx:918-926, :933-941, :951-964.
    let open = ui.find(&format!("changes-open-window-worktree-{LIST}"));
    assert_control(&open, Role::Button, &format!("Open {LIST} in new window"));
    assert_eq!(open.description(), Some("Open in new window"));
    let revert = ui.find(&format!("changes-revert-worktree-{LIST}"));
    assert_control(&revert, Role::Button, "Revert change (restore to HEAD)");
    assert_eq!(revert.description(), None);
    let delete = ui.find(&format!("changes-delete-worktree-{LIST}"));
    assert_control(&delete, Role::Button, "Delete file (git rm)");
    assert_eq!(
        delete.description(),
        Some("Delete file (git rm — stages deletion)")
    );
    // An untracked file has no revert, and its delete says so.
    assert!(!ui.drawn(&format!("changes-revert-untracked-{POLL}")));
    let delete = ui.find(&format!("changes-delete-untracked-{POLL}"));
    assert_control(&delete, Role::Button, "Delete file from disk");
    assert_eq!(delete.description(), None);
}

#[test]
fn a_folder_row_says_expand_or_collapse() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("changes-view-options");
    ui.click("changes-group-by-directory");
    // ChangesList.tsx:748-775: the chevron's `aria-label` and
    // `aria-expanded`, the name button's `title`.
    let dir = ui.find("changes-dir-worktree-components/git");
    assert_control(&dir, Role::Button, "Collapse components/git");
    assert_eq!(dir.expanded(), Some(true));
    assert_eq!(dir.description(), Some("components/git"));
    // ChangesList.tsx:757-769.
    let check = ui.find("changes-dir-check-worktree-components/git");
    assert_control(
        &check,
        Role::CheckBox,
        "Include all files in components/git in commit",
    );
    assert_eq!(check.toggled(), Some(Toggled::False));
    ui.click(&format!("change-check-worktree-{LIST}"));
    assert_eq!(
        ui.find("changes-dir-check-worktree-components/git")
            .toggled(),
        Some(Toggled::Mixed)
    );
    ui.click(&format!("change-check-worktree-{VIEWER}"));
    assert_eq!(
        ui.find("changes-dir-check-worktree-components/git")
            .toggled(),
        Some(Toggled::True)
    );
    ui.click("changes-dir-worktree-components/git");
    let dir = ui.find("changes-dir-worktree-components/git");
    assert_control(&dir, Role::Button, "Expand components/git");
    assert_eq!(dir.expanded(), Some(false));
}

#[test]
fn the_commit_box_buttons_are_named_and_gated() {
    let mut app = app();
    let mut ui = open(&mut app);
    // CommitBox.tsx:413-475. Nothing checked: all three are disabled.
    let generate = ui.find("commit-generate");
    assert_disabled(&generate, Role::Button, "Generate");
    assert_eq!(generate.description(), Some("Check files to commit first"));
    let commit = ui.find("commit-button");
    assert_disabled(&commit, Role::Button, "Commit");
    assert_eq!(commit.description(), None, "the TS button has no title");
    let combo = ui.find("commit-and-push-button");
    assert_disabled(&combo, Role::Button, "Commit & Push");
    assert_eq!(combo.description(), Some("Check files to commit first"));
    // A checked file: Generate and the combo; Commit needs a message.
    ui.click(&format!("change-check-worktree-{LIST}"));
    let generate = ui.find("commit-generate");
    assert_control(&generate, Role::Button, "Generate");
    assert_eq!(
        generate.description(),
        Some("Ask Claude to draft a commit message from the diff")
    );
    let combo = ui.find("commit-and-push-button");
    assert_control(&combo, Role::Button, "Commit & Push");
    assert_eq!(
        combo.description(),
        Some("Generate a commit message, commit, then push (⌘/Ctrl + ⇧ + Enter)")
    );
    assert_disabled(&ui.find("commit-button"), Role::Button, "Commit");
    ui.click("commit-message");
    ui.type_text("fix: the thing");
    assert_control(&ui.find("commit-button"), Role::Button, "Commit");
    assert_eq!(
        ui.find("commit-and-push-button").description(),
        Some("Commit, then push (⌘/Ctrl + ⇧ + Enter)")
    );
}

#[test]
fn the_diff_header_has_two_tab_lists() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click(&row("staged", PAGE));
    // GitFileView.tsx:135-167.
    let modes = ui.find("diff-mode-toggle");
    assert_eq!(modes.role(), Some(Role::TabList));
    assert_eq!(modes.name(), Some("Diff view"));
    let staged = ui.find("diff-mode-staged");
    assert_control(&staged, Role::Tab, "Staged · HEAD → index");
    assert_eq!(staged.selected(), Some(true));
    let worktree = ui.find("diff-mode-worktree");
    assert_control(&worktree, Role::Tab, "Unstaged · index → working");
    assert_eq!(worktree.selected(), Some(false));
    ui.click("diff-mode-worktree");
    assert_eq!(ui.find("diff-mode-staged").selected(), Some(false));
    assert_eq!(ui.find("diff-mode-worktree").selected(), Some(true));
    // GitFileView.tsx:182-222.
    let layout = ui.find("diff-layout-toggle");
    assert_eq!(layout.role(), Some(Role::TabList));
    assert_eq!(layout.name(), Some("Right-pane layout"));
    let unified = ui.find("diff-layout-unified");
    assert_control(&unified, Role::Tab, "Unified");
    assert_eq!(unified.selected(), Some(false));
    assert_eq!(
        unified.description(),
        Some("Unified — single editable panel with diff highlights")
    );
    let split = ui.find("diff-layout-split");
    assert_control(&split, Role::Tab, "Split");
    assert_eq!(split.selected(), Some(true));
    assert_eq!(
        split.description(),
        Some("Side-by-side — old left, current right")
    );
    ui.click("diff-layout-unified");
    assert_eq!(ui.find("diff-layout-unified").selected(), Some(true));
    assert_eq!(ui.find("diff-layout-split").selected(), Some(false));
    // page.tsx:1890-1895.
    assert_control(
        &ui.find("diff-open-window"),
        Role::Button,
        "Open in new window",
    );
    // An untracked file has no old side: Split is disabled.
    ui.click(&row("untracked", POLL));
    let split = ui.find("diff-layout-split");
    assert_disabled(&split, Role::Tab, "Split");
    assert_eq!(
        split.description(),
        Some("Untracked files have no old version to compare")
    );
}

#[test]
fn the_editor_bar_buttons_follow_the_edit() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click(&row("worktree", LIST));
    // FileEditor.tsx:735-759: nothing to discard or save yet.
    let discard = ui.find("git-file-editor-discard");
    assert_disabled(&discard, Role::Button, "Discard edits");
    assert_eq!(
        discard.description(),
        Some("Revert in-editor changes (does not touch the file)")
    );
    let save = ui.find("git-file-editor-save");
    assert_disabled(&save, Role::Button, "Save");
    assert_eq!(save.description(), Some("Save (⌘S)"));
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.type_in_editor("// edited\n", window, cx));
    });
    ui.settle();
    assert_control(
        &ui.find("git-file-editor-discard"),
        Role::Button,
        "Discard edits",
    );
    assert_control(&ui.find("git-file-editor-save"), Role::Button, "Save");
}

#[test]
fn the_console_buttons_are_named_as_in_ts() {
    let mut app = app();
    let mut ui = open(&mut app);
    // GitConsole.tsx:233-255: the strip's button, named by its text.
    assert_control(&ui.find("git-console-toggle"), Role::Button, "Console");
    ui.click("git-console-toggle");
    // GitConsole.tsx:294-345: nothing to copy or clear yet.
    let copy = ui.find("git-console-copy-errors");
    assert_disabled(&copy, Role::Button, "Copy all errors to clipboard");
    assert_eq!(copy.description(), Some("Copy all errors (none yet)"));
    assert_control(
        &ui.find("git-console-scroll-bottom"),
        Role::Button,
        "Scroll to bottom",
    );
    assert_disabled(&ui.find("git-console-clear"), Role::Button, "Clear console");
    assert_control(&ui.find("git-console-hide"), Role::Button, "Hide console");
    // GitConsole.tsx:440-445: an empty prompt can't run.
    let run = ui.find("git-console-prompt-submit");
    assert_disabled(&run, Role::Button, "Run command");
    assert_eq!(run.description(), Some("Run (Enter) — ↑/↓ recall history"));
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.type_in_console("git status", window, cx));
    });
    ui.settle();
    assert_control(
        &ui.find("git-console-prompt-submit"),
        Role::Button,
        "Run command",
    );
    // A failed fetch: an entry and an error, in the strip's name too.
    ui.data.fail("remote", "fatal: unable to access the remote");
    ui.click("git-fetch");
    let copy = ui.find("git-console-copy-errors");
    assert_control(&copy, Role::Button, "Copy all errors to clipboard");
    assert_eq!(copy.description(), Some("Copy all 1 error to clipboard"));
    assert_control(&ui.find("git-console-clear"), Role::Button, "Clear console");
    // The banner's link (page.tsx:1794-1800).
    assert_control(
        &ui.find("git-banner-console"),
        Role::Button,
        "View in console →",
    );
    ui.click("git-console-hide");
    let n = ui.page(|p| p.console.entries.len());
    assert_control(
        &ui.find("git-console-toggle"),
        Role::Button,
        &format!("Console {n} 1 err"),
    );
}

#[test]
fn the_console_strip_name_counts_what_it_shows() {
    use claudius_git::console::toggle_name;
    assert_eq!(toggle_name(0, 0), "Console");
    assert_eq!(toggle_name(3, 0), "Console 3");
    assert_eq!(toggle_name(3, 2), "Console 3 2 err");
}

#[test]
fn the_branch_switcher_is_named_as_in_ts() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("branch-switcher-button");
    // BranchSwitcher.tsx:480-484, :566-573.
    assert_control(&ui.find("branch-switcher-refresh"), Role::Button, "Refresh");
    assert_control(&ui.find("branch-switcher-new"), Role::Button, "New branch…");
    // A row (BranchSwitcher.tsx:665-689): its text, and the `title` when
    // the upstream makes the text more than the name.
    let (kind, name, upstream) = ui.page(|p| {
        let b = p
            .branches
            .branches
            .iter()
            .find(|b| b.is_local() && b.upstream.is_some())
            .expect("a local branch with an upstream");
        (b.kind.clone(), b.name.clone(), b.upstream.clone().unwrap())
    });
    let pick = ui.find(&format!("branch-row-{kind}-{name}"));
    assert_control(&pick, Role::Button, &format!("{name} {upstream}"));
    assert_eq!(pick.description(), Some(name.as_str()));
    let remote = ui.page(|p| {
        p.branches
            .branches
            .iter()
            .find(|b| b.is_remote())
            .map(|b| (b.kind.clone(), b.name.clone()))
            .expect("a remote branch")
    });
    let pick = ui.find(&format!("branch-row-{}-{}", remote.0, remote.1));
    assert_control(&pick, Role::Button, &remote.1);
    assert_eq!(pick.description(), None);
    // The chevron (BranchSwitcher.tsx:692-709): `title`, `aria-expanded`.
    let id = format!("branch-actions-{kind}-{name}");
    let toggle = ui.find(&id);
    assert_control(&toggle, Role::Button, "Show branch actions");
    assert_eq!(toggle.expanded(), Some(false));
    ui.click(&id);
    let toggle = ui.find(&id);
    assert_control(&toggle, Role::Button, "Hide branch actions");
    assert_eq!(toggle.expanded(), Some(true));
    // The flyout (BranchSwitcher.tsx:586-599): an unnamed menu of items.
    let menu = ui.find("branch-menu");
    assert_eq!(menu.role(), Some(Role::Menu));
    assert_eq!(menu.name(), None);
    let first = ui.find("branch-menu-item-0");
    assert_eq!(first.role(), Some(Role::MenuItem));
    assert!(first.name().is_some_and(|n| !n.is_empty()));
}

#[test]
fn the_row_menu_is_a_named_menu_of_items() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.right_click(&row("worktree", LIST));
    // ChangeContextMenu.tsx:393-396.
    let menu = ui.find("change-context-menu");
    assert_eq!(menu.role(), Some(Role::Menu));
    assert_eq!(menu.name(), Some(format!("Actions for {LIST}").as_str()));
    // ChangeContextMenu.tsx:527-534: named by its label.
    let labels = ui.page(|p| {
        p.menu_items()
            .into_iter()
            .filter_map(|i| match i {
                claudius_git::menu::MenuItem::Item(e) => Some((e.test_id, e.label, e.disabled)),
                _ => None,
            })
            .collect::<Vec<_>>()
    });
    assert!(labels.len() > 5);
    assert!(labels.iter().any(|(_, _, d)| *d), "a disabled item");
    for (id, label, disabled) in labels {
        let item = ui.find(id);
        if disabled {
            assert_disabled(&item, Role::MenuItem, label);
        } else {
            assert_control(&item, Role::MenuItem, label);
        }
    }
    // ChangeContextMenu.tsx:480-486: the Git item opens a submenu.
    let git = ui.find("change-menu-git");
    assert_control(&git, Role::MenuItem, "Git");
    assert_eq!(git.expanded(), Some(false));
    ui.click("change-menu-git");
    assert_eq!(ui.find("change-menu-git").expanded(), Some(true));
    let sub = ui.find("change-context-submenu");
    assert_eq!(sub.role(), Some(Role::Menu));
    assert_eq!(sub.name(), None);
    assert_eq!(ui.find("change-menu-git-add").role(), Some(Role::MenuItem));
}

#[test]
fn the_file_window_refresh_is_named() {
    let app = app();
    probe::enable();
    let data = FixtureGitData::demo();
    let git: Arc<dyn GitData> = Arc::new(data.clone());
    let (handle, _screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| {
                    GitScreen::file_page(
                        git,
                        scope(),
                        LIST,
                        None,
                        ThemeName::Dark,
                        claudius_git::view::Prefs::default(),
                        cx,
                    )
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(1200.), px(800.)));
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    // GitFileWindow.tsx:61-66: `aria-label` and `title`.
    let refresh = cx
        .update(|window, _| probe::find(window, "git-window-refresh"))
        .expect("the window's refresh");
    assert_control(&refresh, Role::Button, "Refresh");
    assert_eq!(refresh.description(), Some("Refresh — re-run git status"));
    // The pop-out mounts no key handler: nothing takes the focus.
    assert_eq!(cx.update(|window, cx| window.focused(cx)), None);
}

// ---- the keyboard ----------------------------------------------------------

#[test]
fn the_arrows_walk_the_changes_without_a_click() {
    let mut app = app();
    let mut ui = open(&mut app);
    // ChangesList.tsx:403 listens on the window; here the page takes the
    // focus as it shows.
    assert!(ui.focused().is_some(), "the page has the focus on arrival");
    assert_eq!(ui.selected(), None);
    ui.keys("down");
    assert_eq!(
        ui.selected(),
        Some(("lib/server/git.ts".into(), DiffMode::Staged))
    );
    ui.keys("down");
    assert_eq!(
        ui.selected(),
        Some(("lib/shared/commit-prefix.ts".into(), DiffMode::Staged))
    );
    ui.keys("up");
    assert_eq!(
        ui.selected(),
        Some(("lib/server/git.ts".into(), DiffMode::Staged))
    );
    // The selected row says so.
    assert_eq!(
        ui.find(&row("staged", "lib/server/git.ts")).selected(),
        Some(true)
    );
    // A remount (leaving and coming back) focuses it again.
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        window.blur(cx);
        screen.update(cx, |s, cx| {
            s.sync(None, ThemeName::Dark, cx);
            s.sync(Some(scope()), ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert!(ui.focused().is_some());
    ui.keys("down");
    assert_eq!(
        ui.selected(),
        Some(("lib/server/git.ts".into(), DiffMode::Staged))
    );
}

/// U22k4: the names of the page's text fields, as the editors
/// gpui-component draws carry them.
#[test]
fn the_text_fields_are_named() {
    let mut app = app();
    let mut ui = open(&mut app);
    // CommitBox.tsx:376 `aria-label="Commit message"` on the textarea; it
    // is the page's only text field until the console or a filter opens.
    assert_eq!(
        ui.fields(),
        [(
            Some(Role::MultilineTextInput),
            "Commit message".to_owned(),
            String::new()
        )]
    );
    ui.click("commit-message");
    ui.type_text("fix: the thing");
    assert_eq!(
        ui.fields(),
        [(
            Some(Role::MultilineTextInput),
            "Commit message".to_owned(),
            "fix: the thing".to_owned()
        )],
        "the name stays once the placeholder is gone"
    );

    // While a draft is being generated the placeholder says so
    // (CommitBox.tsx:380) and the name stays the `aria-label`: a field
    // named by its placeholder alone would change its name here. The
    // press and the next frame happen with no task run in between, so the
    // fixture has not answered yet.
    let mut app = self::app();
    let mut ui = open(&mut app);
    ui.click(&format!("change-check-worktree-{LIST}"));
    let at = ui
        .cx
        .debug_bounds("commit-generate")
        .expect("Generate is drawn")
        .center();
    let (generating, fields) = {
        let screen = ui.screen.clone();
        ui.cx.update(|window, cx| {
            for event in [
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                }),
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                }),
            ] {
                window.dispatch_event(event, cx);
            }
            window.draw(cx).clear(cx);
            let generating = screen
                .read(cx)
                .page()
                .is_some_and(|p| p.commit_box.generating);
            let fields: Vec<_> = probe::fields(window)
                .iter()
                .map(|f| {
                    (
                        f.name().map(str::to_owned),
                        f.placeholder().map(str::to_owned),
                    )
                })
                .collect();
            (generating, fields)
        })
    };
    assert!(generating, "the draft is still on its way");
    assert_eq!(
        fields,
        [(
            Some("Commit message".to_owned()),
            Some("Generating commit message…".to_owned())
        )]
    );
}

/// The page after `n` Tabs from its arrival and a press of `key`.
fn tabbed(app: &mut TestAppContext, n: usize, key: &'static str) -> Ui {
    let mut ui = open(app);
    ui.data.clear_calls();
    ui.tab(n);
    ui.press(key);
    ui
}

#[test]
fn tab_walks_the_header_in_the_dom_order() {
    // page.tsx:1600: the Chat link.
    let mut app1 = app();
    let ui = tabbed(&mut app1, 1, "enter");
    assert!(ui.events().contains(&GitEvent::Navigate("/".into())));
    // BranchSwitcher.tsx:448: the chip opens its popover.
    let mut app2 = app();
    let mut ui = tabbed(&mut app2, 2, "space");
    assert!(ui.page(|p| p.branches.open));
    // A second app on this thread: the probe reads this window's nodes
    // only (U22k3; `find` used to refuse the id as ambiguous here).
    assert_control(&ui.find("git-chat-link"), Role::Link, "Chat");
    // The PR badge (page.tsx:1636) is the third stop; Fetch the fourth.
    let mut app4 = app();
    let ui = tabbed(&mut app4, 4, "enter");
    assert_eq!(
        ui.data.actions(),
        vec![Call::Remote {
            op: claudius_git::data::RemoteOp::Fetch
        }]
    );
    // Pull, Pull + resolve and Push are 5 to 7 (each asks first); Stage,
    // Unstage and Rollback are disabled and skipped; Refresh is the eighth.
    let mut app8 = app();
    let ui = tabbed(&mut app8, 8, "space");
    assert_eq!(ui.data.calls(), vec![Call::PrStatus, Call::Status]);
}

#[test]
fn tab_walks_the_changes_in_the_dom_order() {
    // ChangesList.tsx:460: the select-all checkbox comes after the header.
    let mut app9 = app();
    let mut ui = tabbed(&mut app9, 9, "space");
    assert_eq!(ui.page(GitPage::all_checked), Some(true));
    // :571 View options, :482 Refresh changes.
    let mut app10 = app();
    let mut ui = tabbed(&mut app10, 10, "enter");
    assert!(ui.drawn("changes-group-by-directory"), "the menu is open");
    let mut app11 = app();
    let ui = tabbed(&mut app11, 11, "enter");
    assert_eq!(ui.data.calls(), vec![Call::PrStatus, Call::Status]);
    // :674 the first group's button folds it.
    let mut app12 = app();
    let mut ui = tabbed(&mut app12, 12, "space");
    assert!(!ui.drawn(&row("staged", "lib/server/git.ts")));
    assert!(ui.drawn(&row("worktree", LIST)));
    // :857 the first row's checkbox.
    let mut app13 = app();
    let mut ui = tabbed(&mut app13, 13, "space");
    assert!(ui.page(|p| p.checked.contains("lib/server/git.ts")));
    assert_eq!(ui.page(|p| p.checked.len()), 1);
    // :918 its "Open in new window".
    let mut app14 = app();
    let ui = tabbed(&mut app14, 14, "enter");
    assert!(ui.events().iter().any(|e| matches!(
        e,
        GitEvent::OpenInWindow(s) if s.path == "lib/server/git.ts"
    )));
    // Revert and Delete are 15 and 16. The row itself is no stop (the
    // arrows walk the rows): the 17th is the next row's checkbox.
    let mut app17 = app();
    let mut ui = tabbed(&mut app17, 17, "space");
    assert!(ui.page(|p| p.checked.contains("lib/shared/commit-prefix.ts")));
    assert_eq!(ui.page(|p| p.checked.len()), 1);
}

#[test]
fn a_disabled_button_is_skipped_until_it_is_enabled() {
    let mut app = app();
    let mut ui = open(&mut app);
    let page = ui.focused().expect("the page's focus on arrival");
    // With a file checked, Stage is the eighth stop (Refresh was), from
    // the page (the checkbox's press focused the checkbox, U22j2).
    ui.click(&format!("change-check-worktree-{LIST}"));
    ui.cx.update(|window, cx| window.focus(&page, cx));
    ui.settle();
    ui.data.clear_calls();
    ui.tab(8);
    ui.press("enter");
    assert_eq!(
        ui.data.calls()[0],
        Call::Stage {
            paths: vec![LIST.into()],
            op: claudius_git::data::StageOp::Stage,
        }
    );
}

/// U22j2: a mouse press on a control gives it the focus, as Chromium's on
/// a `<button>` or an `<input type=checkbox>` (claudius-a11y's rule for
/// every page). A change row is the exception: the page walks the rows'
/// selection with the arrows, so a row's press focuses the page.
#[test]
fn a_mouse_press_focuses_the_control_and_a_row_s_the_page() {
    let mut app = app();
    let mut ui = open(&mut app);
    let page = ui.focused().expect("the page's focus on arrival");
    let mut seen = vec![page.clone()];
    for id in [
        "changes-view-options",
        "changes-group-staged",
        "git-refresh",
        "git-stage",
        "commit-button",
    ] {
        ui.click(id);
        let at = ui.focused().unwrap_or_else(|| panic!("{id}: a focus"));
        assert!(!seen.contains(&at), "a press on {id} focuses it");
        seen.push(at.clone());
        if id == "changes-view-options" {
            // Its menu covers the group's header: Escape closes it and
            // leaves the focus on the button.
            ui.keys("escape");
            assert!(!ui.drawn("changes-group-by-directory"), "the menu closed");
            assert_eq!(ui.focused(), Some(at));
        }
    }
    // The staged group's header has it after a press: the loop's click
    // closed the group, this one opens it, and Space closes it again.
    let staged = row("staged", "lib/server/git.ts");
    assert!(!ui.drawn(&staged), "closed");
    ui.click("changes-group-staged");
    assert!(ui.drawn(&staged), "open");
    ui.press("space");
    assert!(!ui.drawn(&staged), "closed again");
    // The console's strip goes with its click (the panel replaces it, as
    // GitConsole.tsx's closed strip unmounts): the focus it took is gone,
    // where Chromium's falls to the body.
    ui.click("git-console-toggle");
    assert!(ui.page(|p| p.console.open));
    assert_eq!(ui.focused(), None);
    // A row's checkbox (a control inside the row) takes it too, and the
    // list's keys still work from there, as from the TS's checkbox in the
    // list.
    ui.click(&format!("change-check-worktree-{LIST}"));
    let check = ui.focused().expect("the checkbox");
    assert!(!seen.contains(&check));
    ui.keys("down");
    assert!(ui.selected().is_some());
    // A row's press gives it to the page.
    ui.click(&row("worktree", LIST));
    assert_eq!(ui.focused(), Some(page));
    assert_eq!(ui.selected(), Some((LIST.into(), DiffMode::Worktree)));
}

#[test]
fn a_press_in_the_row_menu_keeps_its_keys() {
    let mut app = app();
    let mut ui = open(&mut app);
    let page = ui.focused().expect("the page's focus on arrival");
    ui.right_click(&row("worktree", LIST));
    let menu = ui.focused().expect("the menu's focus");
    assert_ne!(menu, page);
    // The Git item opens its submenu: the menu keeps the focus (its arrows
    // and Escape go on working).
    ui.click("change-menu-git");
    assert_eq!(ui.focused(), Some(menu));
    assert!(ui.drawn("change-context-submenu"));
    ui.keys("escape");
    assert!(!ui.drawn("change-context-menu"));
    assert_eq!(ui.focused(), Some(page));
}

#[test]
fn the_row_menus_items_are_no_tab_stops() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.right_click(&row("worktree", LIST));
    assert!(ui.drawn("change-context-menu"));
    // The menu's arrows walk its items. Shift-Tab from the menu lands on
    // the page's last control (the console's strip), not on an item.
    ui.keys("shift-tab");
    ui.press("enter");
    assert!(ui.page(|p| p.console.open));
    // And Tab from the menu lands on the page's first control.
    ui.right_click(&row("worktree", LIST));
    assert!(ui.drawn("change-context-menu"));
    ui.tab(1);
    ui.press("enter");
    assert!(ui.events().contains(&GitEvent::Navigate("/".into())));
}

#[test]
fn f4_and_the_rollback_chord_work_from_a_focused_control() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.keys("down");
    assert_eq!(
        ui.selected(),
        Some(("lib/server/git.ts".into(), DiffMode::Staged))
    );
    // Tab moves the focus to a button: the page's keys still apply
    // (page.tsx:858-864 only leaves out text fields and the menu).
    ui.tab(4);
    ui.keys("f4");
    let url = format!("/{WS}/files?path=lib%2Fserver%2Fgit.ts");
    assert!(ui.events().contains(&GitEvent::Navigate(url)));
    ui.keys("alt-cmd-z");
    assert!(ui.drawn("git-question"), "the rollback asks first");
    // Not in the confirm: F4 does nothing there.
    let before = ui.events().len();
    ui.keys("f4");
    assert_eq!(ui.events().len(), before);
    ui.click("git-question-cancel");
    // Not while typing: the commit message keeps F4.
    ui.click("commit-message");
    let before = ui.events().len();
    ui.keys("f4");
    assert_eq!(ui.events().len(), before);
    // Not in the row menu.
    ui.right_click(&row("worktree", LIST));
    let before = ui.events().len();
    ui.keys("f4");
    assert!(
        !ui.events()[before..]
            .iter()
            .any(|e| matches!(e, GitEvent::Navigate(_)))
    );
}

/// U22k2: Tab scrolls the control it focuses into the changes list, as a
/// browser does in the TS's `overflow-y-auto` column; arriving on the page
/// (which focuses it) scrolls nothing.
#[test]
fn tab_scrolls_the_focused_control_into_the_changes_list() {
    let mut app = app();
    let mut ui = open(&mut app);
    // At 320 px the wrapped footer is 94 px tall (U12g1), leaving
    // 173 px for the 282 px list in this short window.
    ui.cx.simulate_resize(size(px(1440.), px(454.)));
    ui.settle();
    assert_eq!(
        ui.find("changes-scroll").bounds.unwrap().size.height,
        px(173.)
    );
    // Keep the 179 px viewport for the Tab sequence below. At 173 px
    // the previous row already needs to scroll by 3 px.
    ui.cx.simulate_resize(size(px(1440.), px(460.)));
    ui.settle();
    let area = ui.find("changes-scroll").bounds.unwrap();
    assert_eq!(area.size.height, px(179.));
    let list_top = |ui: &mut Ui| ui.cx.debug_bounds("changes-list").unwrap().top();
    // Arriving focused the page (ChangesList.tsx:403): nothing scrolled.
    assert!(ui.focused().is_some());
    assert_eq!(list_top(&mut ui), area.top());
    let check = format!("change-check-worktree-{VIEWER}");
    let before = ui.find(&check).bounds.unwrap();
    assert!(before.bottom() > area.bottom(), "below the fold");

    // Tab's presses and releases: the header (8 stops), the list's own
    // three, the first group's button and its four rows of four, the
    // second group's button and its first row. All of that is in view.
    for _ in 0..33 {
        ui.press("tab");
    }
    assert_eq!(list_top(&mut ui), area.top(), "nothing to show yet");
    // The next stop is the DiffViewer row's checkbox, 15 px past the end.
    ui.press("tab");
    let shown = ui.find(&check).bounds.unwrap();
    assert_eq!(shown.bottom(), area.bottom(), "its end at the area's end");
    assert_eq!(
        list_top(&mut ui),
        area.top() - (before.bottom() - area.bottom())
    );
    ui.press("space");
    assert!(
        ui.page(|p| p.checked.contains(VIEWER)),
        "the control Tab focused is the one that was shown"
    );

    // Shift-Tab, back up to the list's first control ("Select all
    // changes"): the header row it is in was scrolled out, and is shown
    // again by the least that shows each control on the way.
    let scrolled = list_top(&mut ui);
    for _ in 0..25 {
        ui.press("shift-tab");
    }
    let all = ui.find("changes-select-all").bounds.unwrap();
    assert!(all.top() >= area.top() && all.bottom() <= area.bottom());
    assert!(list_top(&mut ui) > scrolled, "scrolled back up");
    ui.press("space");
    assert_eq!(ui.page(GitPage::all_checked), Some(true));
}

// ---- U22k2b: the arrows scroll the selected change into view ---------------

/// The page in a short window, where the changes list (282 px of rows)
/// has 139 px, and the list's area.
fn short(app: &mut TestAppContext) -> (Ui, gpui::Bounds<gpui::Pixels>) {
    let mut ui = open(app);
    ui.cx.simulate_resize(size(px(1440.), px(420.)));
    ui.settle();
    let area = ui.find("changes-scroll").bounds.unwrap();
    (ui, area)
}

impl Ui {
    fn list_top(&mut self) -> gpui::Pixels {
        self.cx.debug_bounds("changes-list").unwrap().top()
    }

    /// Where a change's row is drawn (also outside the list's area).
    fn row_bounds(&mut self, s: &DiffSelection) -> gpui::Bounds<gpui::Pixels> {
        self.cx
            .debug_bounds(leak(&row(s.mode.as_str(), &s.path)))
            .unwrap_or_else(|| panic!("{} isn't drawn", s.path))
    }

    /// The file rows in the order the arrows walk them.
    fn order(&mut self) -> Vec<DiffSelection> {
        self.page(|p| {
            nav_order(
                &p.groups(),
                p.group_by_directory,
                &p.collapsed_groups,
                &p.collapsed_dirs,
            )
        })
    }

    /// The wheel over the changes list, `dy` px (negative: towards its end).
    fn wheel(&mut self, dy: f32) {
        let position = self.find("changes-scroll").bounds.unwrap().center();
        self.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        });
        self.settle();
    }
}

fn inside(row: gpui::Bounds<gpui::Pixels>, area: gpui::Bounds<gpui::Pixels>) -> bool {
    row.top() >= area.top() && row.bottom() <= area.bottom()
}

/// ChangesList.tsx:400, `rowEl.scrollIntoView({ block: "nearest" })`: ↓ and
/// ↑ scroll the row they select into the list by the least that shows it,
/// and not at all when it is in view.
#[test]
fn the_arrows_scroll_the_selected_change_into_view() {
    let mut app = app();
    let (mut ui, area) = short(&mut app);
    let order = ui.order();
    assert!(order.len() >= 8, "{} rows", order.len());
    assert_eq!(ui.list_top(), area.top(), "at its start on arrival");

    // ↓ through every row.
    let (mut stayed, mut moved) = (0, 0);
    for next in &order {
        let before = ui.row_bounds(next);
        let top = ui.list_top();
        ui.keys("down");
        assert_eq!(ui.page(|p| p.selected.clone()).as_ref(), Some(next));
        let after = ui.row_bounds(next);
        if inside(before, area) {
            assert_eq!(ui.list_top(), top, "{} was in view", next.path);
            stayed += 1;
        } else {
            // Past the end: its end comes to the area's end, no further.
            assert!(before.bottom() > area.bottom(), "{}", next.path);
            assert_eq!(after.bottom(), area.bottom(), "{}", next.path);
            assert_eq!(ui.list_top(), top - (before.bottom() - area.bottom()));
            moved += 1;
        }
        assert!(inside(after, area), "{} shows", next.path);
    }
    assert!(stayed >= 3 && moved >= 3, "{stayed} stayed, {moved} moved");
    let end = ui.list_top();
    assert!(end < area.top());

    // ↑ back to the first: a row above the area comes to its start.
    let (mut stayed, mut moved) = (0, 0);
    for next in order.iter().rev().skip(1) {
        let before = ui.row_bounds(next);
        let top = ui.list_top();
        ui.keys("up");
        assert_eq!(ui.page(|p| p.selected.clone()).as_ref(), Some(next));
        let after = ui.row_bounds(next);
        if inside(before, area) {
            assert_eq!(ui.list_top(), top, "{} was in view", next.path);
            stayed += 1;
        } else {
            assert!(before.top() < area.top(), "{}", next.path);
            assert_eq!(after.top(), area.top(), "{}", next.path);
            assert_eq!(ui.list_top(), top + (area.top() - before.top()));
            moved += 1;
        }
    }
    assert!(stayed >= 3 && moved >= 3, "{stayed} stayed, {moved} moved");
    // The first row shows, but the list's own header above it stays
    // scrolled out: "nearest" shows the row and no more.
    assert!(ui.list_top() < area.top() && ui.list_top() > end);
}

/// The TS scrolls the row into view on every ↑ / ↓, also when the
/// selection was already at the list's end and does not move
/// (ChangesList.tsx:390-401).
#[test]
fn an_arrow_at_the_lists_end_shows_the_selected_row_again() {
    let mut app = app();
    let (mut ui, area) = short(&mut app);
    let order = ui.order();
    let last = order.last().unwrap().clone();
    ui.keys("up");
    assert_eq!(ui.page(|p| p.selected.clone()), Some(last.clone()));
    assert_eq!(ui.row_bounds(&last).bottom(), area.bottom());
    // The wheel takes the list back to its start: the row is out again.
    ui.wheel(1000.);
    assert_eq!(ui.list_top(), area.top());
    assert!(!inside(ui.row_bounds(&last), area));
    ui.keys("down");
    assert_eq!(ui.page(|p| p.selected.clone()), Some(last.clone()));
    assert_eq!(ui.row_bounds(&last).bottom(), area.bottom());
    // And from the first row, ↑.
    for _ in 1..order.len() {
        ui.keys("up");
    }
    assert_eq!(ui.page(|p| p.selected.clone()), Some(order[0].clone()));
    ui.wheel(-1000.);
    assert!(!inside(ui.row_bounds(&order[0]), area));
    ui.keys("up");
    assert_eq!(ui.row_bounds(&order[0]).top(), area.top());
}

/// Only the arrows scroll: a click that selects a row leaves the list
/// where it is, whether the row is whole or cut by the area's edge (a
/// click in the TS focuses the row with no scroll); and the page's own
/// wheel scroll is not undone by a later draw.
#[test]
fn a_click_on_a_row_scrolls_nothing() {
    let mut app = app();
    let (mut ui, area) = short(&mut app);
    let order = ui.order();
    // A row in view.
    ui.click(&row(order[1].mode.as_str(), &order[1].path));
    assert_eq!(ui.page(|p| p.selected.clone()), Some(order[1].clone()));
    assert_eq!(ui.list_top(), area.top());
    // The wheel moves the list until the area's end cuts a row with 4 px
    // or more of it showing, and redraws leave the list there.
    let mut cut = None;
    for _ in 0..30 {
        cut = order.iter().find(|s| {
            let b = ui.row_bounds(s);
            b.top() + px(4.) <= area.bottom() && b.bottom() > area.bottom()
        });
        if cut.is_some() {
            break;
        }
        ui.wheel(-2.);
    }
    let cut = cut.expect("a row the area's end cuts").clone();
    let top = ui.list_top();
    ui.settle();
    ui.click("git-refresh");
    assert_eq!(ui.list_top(), top, "the page's own scroll stays");
    // A click on the part that shows selects it and scrolls nothing.
    let at = point(area.center().x, ui.row_bounds(&cut).top() + px(2.));
    ui.cx.simulate_click(at, Modifiers::none());
    ui.settle();
    assert_eq!(ui.page(|p| p.selected.clone()), Some(cut.clone()));
    assert_eq!(ui.list_top(), top, "the click scrolled nothing");
    assert!(!inside(ui.row_bounds(&cut), area));
    // The next arrow then shows the row it selects from where the list is.
    let i = order.iter().position(|s| *s == cut).unwrap();
    let before = ui.row_bounds(&order[i + 1]);
    assert!(before.bottom() > area.bottom());
    ui.keys("down");
    assert_eq!(ui.row_bounds(&order[i + 1]).bottom(), area.bottom());
    assert_eq!(ui.list_top(), top - (before.bottom() - area.bottom()));
}

/// The arrows and Tab's reveal (U22k2) share the list: each scrolls by the
/// least that shows its own target, from where the other left the list.
#[test]
fn the_arrows_and_tabs_reveal_share_the_list() {
    let mut app = app();
    let (mut ui, area) = short(&mut app);
    let order = ui.order();
    // ↑ from nothing selects the last row: the list is at its end.
    ui.keys("up");
    let end = ui.list_top();
    assert!(end < area.top());
    // Tab to "Select all changes" (the ninth stop), which the list's
    // header holds: Tab's reveal brings the list back up to it.
    for _ in 0..9 {
        ui.press("tab");
    }
    assert!(ui.list_top() > end);
    assert!(inside(ui.find("changes-select-all").bounds.unwrap(), area));
    ui.press("space");
    assert_eq!(ui.page(GitPage::all_checked), Some(true));
    // The arrows still work from the focused control (the selection is
    // not the focus) and scroll the list for the selected row again.
    ui.keys("up");
    let above = order[order.len() - 2].clone();
    assert_eq!(ui.page(|p| p.selected.clone()), Some(above.clone()));
    assert!(inside(ui.row_bounds(&above), area));
    assert!(ui.list_top() < area.top());
    ui.keys("down");
    assert_eq!(ui.list_top(), end);
}

/// Two steps with no frame drawn between them (a key bound to several
/// actions, a caller of the actions): the second reads the rows where the
/// first one's scroll put them, not where the last frame painted them.
#[test]
fn two_steps_before_the_next_frame_scroll_as_two_keys() {
    let mut app = app();
    let (mut ui, area) = short(&mut app);
    let order = ui.order();
    // By the keys, a frame after each: where the list ends up on the
    // second row past the fold.
    let first_out = order
        .iter()
        .position(|s| !inside(ui.row_bounds(s), area))
        .expect("a row past the fold");
    for _ in 0..first_out + 2 {
        ui.keys("down");
    }
    let by_keys = ui.list_top();
    assert_eq!(
        ui.page(|p| p.selected.clone()),
        Some(order[first_out + 1].clone())
    );
    drop(ui);

    let mut app = self::app();
    let (mut ui, area) = short(&mut app);
    for _ in 0..first_out {
        ui.keys("down");
    }
    assert_eq!(ui.list_top(), area.top());
    ui.cx.update(|window, cx| {
        window.dispatch_action(Box::new(SelectNext), cx);
        window.dispatch_action(Box::new(SelectNext), cx);
    });
    ui.settle();
    assert_eq!(
        ui.page(|p| p.selected.clone()),
        Some(order[first_out + 1].clone())
    );
    assert_eq!(ui.list_top(), by_keys);
    assert_eq!(ui.row_bounds(&order[first_out + 1]).bottom(), area.bottom());
}

/// A list that fits its area never scrolls.
#[test]
fn the_arrows_scroll_nothing_in_a_list_that_fits() {
    let mut app = app();
    let mut ui = open(&mut app);
    let area = ui.find("changes-scroll").bounds.unwrap();
    let order = ui.order();
    for _ in 0..order.len() + 1 {
        ui.keys("down");
        assert_eq!(ui.list_top(), area.top());
    }
    ui.keys("up");
    assert_eq!(ui.list_top(), area.top());
}

/// `scrollIntoView({ block: "nearest" })` as an offset (0 at the list's
/// start, `-max` at its end).
#[test]
fn reveal_offset_is_the_nearest_scroll() {
    let view = (100., 200.);
    // In view (also flush with either edge): the offset stays.
    assert_eq!(reveal_offset((120., 140.), view, -30., 300.), -30.);
    assert_eq!(reveal_offset((100., 120.), view, -30., 300.), -30.);
    assert_eq!(reveal_offset((180., 200.), view, -30., 300.), -30.);
    // Past the end: its end to the view's end.
    assert_eq!(reveal_offset((190., 210.), view, -30., 300.), -40.);
    assert_eq!(reveal_offset((300., 320.), view, 0., 300.), -120.);
    // Before the start: its start to the view's start.
    assert_eq!(reveal_offset((90., 110.), view, -30., 300.), -20.);
    assert_eq!(reveal_offset((-50., -30.), view, -200., 300.), -50.);
    // Taller than the view: its start wins when it runs past the end
    // only; one that covers the view stays.
    assert_eq!(reveal_offset((150., 300.), view, -30., 300.), -80.);
    assert_eq!(reveal_offset((50., 300.), view, -30., 300.), -30.);
    // Never past either end of the list.
    assert_eq!(reveal_offset((90., 110.), view, -5., 300.), 0.);
    assert_eq!(reveal_offset((190., 260.), view, -280., 300.), -300.);
    // A list that fits has nowhere to go.
    assert_eq!(reveal_offset((190., 260.), view, 0., 0.), 0.);
    assert_eq!(reveal_offset((190., 260.), view, 0., -4.), 0.);
}

/// U22k7: a browser's Tab leaves the commit box's `<textarea>`
/// (CommitBox.tsx:376). gpui-base's multi-line editor binds Tab and
/// Shift-Tab to indent and outdent, which kept the keyboard in the box:
/// the lap ends, both ways, and the message keeps no indent.
#[test]
fn tab_and_shift_tab_leave_the_commit_message() {
    fn message(ui: &mut Ui) -> String {
        let fields = ui.fields();
        let (_, _, text) = fields
            .iter()
            .find(|(_, name, _)| name == "Commit message")
            .expect("the commit box");
        text.clone()
    }
    for key in ["tab", "shift-tab"] {
        let app = &mut app();
        let mut ui = open(app);
        let step = |ui: &mut Ui| {
            ui.cx.simulate_keystrokes(key);
            ui.settle();
            ui.focused()
        };
        let first = step(&mut ui);
        let lap = (1..=120).find(|_| step(&mut ui) == first).unwrap_or(121);
        // The demo's stops, each once (121: the focus never came back).
        assert_eq!(lap, 50, "{key}");
    }

    let app = &mut app();
    let mut ui = open(app);
    let at = (1..=60)
        .find(|_| {
            ui.cx.simulate_keystrokes("tab");
            ui.settle();
            ui.type_text("x");
            message(&mut ui) == "x"
        })
        .expect("Tab reaches the commit message");
    assert!(at > 1);
    ui.cx.simulate_keystrokes("tab");
    ui.settle();
    ui.type_text("y");
    assert_eq!(message(&mut ui), "x", "Tab left the box");
    ui.cx.simulate_keystrokes("shift-tab");
    ui.settle();
    ui.type_text("z");
    assert_eq!(message(&mut ui), "xz", "and Shift-Tab came back");
    ui.cx.simulate_keystrokes("shift-tab");
    ui.settle();
    ui.type_text("w");
    assert_eq!(message(&mut ui), "xz", "Shift-Tab left it");
}

// ---- U22k2a: the branch list follows Tab's focus ---------------------------

/// The branch switcher's list (BranchSwitcher.tsx's `max-h-80
/// overflow-y-auto`): a branch below the fold comes into view when Tab
/// reaches it, by its end; opening the popover (which focuses its filter)
/// scrolls nothing; and the list opens at its start again the next time.
#[test]
fn tab_scrolls_the_focused_branch_into_the_branch_list() {
    let mut app = app();
    let mut repo = FixtureGitData::demo().repo();
    let model = repo
        .branches
        .iter()
        .find(|b| b.is_local() && !b.current && b.upstream.is_none())
        .expect("a plain local branch")
        .clone();
    for i in 0..30 {
        let mut b = model.clone();
        b.name = format!("topic/{i:02}");
        repo.branches.push(b);
    }
    let mut ui = open_with(&mut app, FixtureGitData::new(repo));
    ui.click("branch-switcher-button");
    let area = ui.find("branch-switcher-list").bounds.unwrap();
    let row = |ui: &mut Ui, i: usize| {
        let b = ui.find(&format!("branch-row-local-topic/{i:02}")).bounds;
        b.unwrap()
    };
    let first = row(&mut ui, 0);
    let was = row(&mut ui, 20);
    assert!(inside(first, area) && was.top() > area.bottom());

    // Tab's presses and releases, down the list: two stops a branch (its
    // button and its chevron). Branch 20 is shown by its end, when the
    // focus reaches it and not before.
    ui.data.clear_calls();
    let mut steps = 0;
    while row(&mut ui, 20).bottom() != area.bottom() {
        assert!(steps < 80, "branch 20 never came into view");
        if steps > 0 {
            assert!(row(&mut ui, 20).bottom() > area.bottom(), "step {steps}");
        }
        ui.press("tab");
        steps += 1;
    }
    assert!(row(&mut ui, 0).bottom() < area.top(), "the list scrolled");
    ui.press("enter");
    assert!(
        matches!(
            ui.data.actions().as_slice(),
            [Call::Checkout { name, .. }] if name == "topic/20"
        ),
        "the control Tab focused is the one that was shown: {:?}",
        ui.data.actions()
    );

    // Closed and opened again: at its start, as before it was marked.
    if ui.page(|p| p.branches.open) {
        ui.click("branch-switcher-button");
    }
    assert!(!ui.page(|p| p.branches.open));
    ui.click("branch-switcher-button");
    let area = ui.find("branch-switcher-list").bounds.unwrap();
    // (one row further down: the branch checked out left "Current")
    assert_eq!(row(&mut ui, 0).top(), first.top() + first.size.height);
    assert!(inside(row(&mut ui, 0), area));
}

// ---- U22m: live regions --------------------------------------------------------

#[test]
fn file_editor_live_regions_carry_role_live_and_value() {
    let mut app = app();
    let mut ui = open(&mut app);

    // 1. Written flash (`FileEditor.tsx:708`, aria-live="polite").
    ui.click(&format!("change-row-worktree-{LIST}"));
    ui.click("git-file-editor-textarea");
    ui.cx.simulate_input("x");
    ui.settle();
    ui.click("git-file-editor-save");
    let written = ui.find("git-file-editor-written");
    assert_eq!(written.role(), Some(Role::Status));
    assert_eq!(written.live(), Some(Live::Polite));
    assert_eq!(written.value(), Some("✓ written"));

    // 2. Encoding read-only banner (`FileEditor.tsx:772`, role="status").
    let mut latin = claudius_git::fixture::file_payload(VIEWER, "caf\u{e9}\n");
    latin.encoding = Some("latin1".into());
    latin.editable = Some(false);
    latin.read_only_reason = Some("Saving isn't supported for Latin-1 files.".into());
    ui.data.put_file_payload(latin);
    ui.click(&format!("change-row-worktree-{VIEWER}"));
    let ro = ui.find("git-file-editor-encoding-readonly");
    assert_eq!(ro.role(), Some(Role::Status));
    assert_eq!(ro.live(), Some(Live::Polite));
    assert_eq!(
        ro.value(),
        Some("Saving isn't supported for Latin-1 files.")
    );

    // 3. Binary file placeholder (`BinaryFilePlaceholder.tsx:48`, role="status").
    let mut bin = claudius_git::fixture::file_payload(LIST, "");
    bin.binary = Some(true);
    bin.size_bytes = 4096.0;
    bin.editable = Some(false);
    ui.data.put_file_payload(bin);
    ui.click(&format!("change-row-worktree-{LIST}"));
    let placeholder = ui.find("git-file-editor-binary-placeholder");
    assert_eq!(placeholder.role(), Some(Role::Status));
    assert_eq!(placeholder.live(), Some(Live::Polite));
    assert!(
        placeholder
            .value()
            .unwrap_or_default()
            .contains("Binary file — not shown as text"),
        "{:?}",
        placeholder.value()
    );
}

#[test]
fn shift_f10_and_show_context_menu_open_a_change_row_s_menu() {
    let mut app = app();
    let mut ui = open(&mut app);
    let sel = row("worktree", LIST);
    let node = ui.find(&sel);
    assert!(
        node.node()
            .supports_action(gpui::accesskit::Action::ShowContextMenu),
        "change row offers VoiceOver's ShowContextMenu action"
    );
    ui.click(&sel);
    assert!(ui.page(|p| p.menu.is_none()));
    ui.keys("shift-f10");
    assert!(
        ui.page(|p| p.menu.as_ref().is_some_and(|m| m.file.path == LIST)),
        "Shift-F10 opens the selected change's context menu"
    );
}

#[test]
fn read_only_diff_and_console_take_tab_only_on_overflow() {
    use claudius_git::console::ConsoleStatus;
    let mut app = app();
    let data = FixtureGitData::demo();
    let path = "docs/old-notes.md";
    data.put_diff(
        path,
        DiffMode::Worktree,
        &format!("@@ -1,100 +0,0 @@\n{}", "-old\n".repeat(100)),
    );
    let mut ui = open_with(&mut app, data);
    ui.click(&row("worktree", path));
    let diff = ui.find("diff-rows");
    assert_eq!(diff.role(), Some(Role::Group));
    assert!(diff.focusable());

    ui.click("git-console-toggle");
    assert!(!ui.find("git-console-body").focusable());
    let screen = ui.screen.clone();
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
    assert!(ui.find("git-console-body").focusable());
    let offset = |ui: &mut Ui| ui.cx.read(|cx| screen.read(cx).console_scroll().offset().y);
    let bottom = offset(&mut ui);
    assert!(bottom < px(0.));
    ui.click("git-console-body");
    // Plain arrows navigate the selected files (ChangesList.tsx).
    ui.keys("home");
    // Past the keyboard scroll's motion (U22k2d1m13).
    ui.cx
        .executor()
        .advance_clock(claudius_a11y::scroller::GLIDE);
    ui.settle();
    assert_eq!(offset(&mut ui), px(0.));
    ui.click("git-console-clear");
    assert!(!ui.find("git-console-body").focusable());
}
