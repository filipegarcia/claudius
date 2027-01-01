//! The Git file route (U31): `/<ws>/git/file?path=…&mode=…` in the main
//! window. `app/[workspaceId]/git/file/page.tsx` renders `GitFileWindow` as
//! the whole page (the header, then the change's diff / editor pane) and
//! mounts no `SideNav`, so the shell draws it as the content area without
//! the rails (`ui::shell`) and doesn't keep it in the route memory (the
//! `WorkspaceSwitcher` whose effect writes it isn't mounted). The Git page's
//! "Open in new window" still opens U12b's pop-out window
//! (`GitScreen::open_file_window`); this is the same screen,
//! [`GitScreen::file_page`], on the route.
//!
//! The page follows the route each frame: a first visit or another
//! workspace mounts a new page (Next remounts on the `[workspaceId]`
//! param), another `?path=` on the same workspace keeps it
//! ([`GitScreen::sync_file`]), leaving the route unmounts it. It reads the
//! Git page's data, and its toggles from the shell's store; its Unified /
//! Split choice goes back to the store and to the Git page.

use std::collections::HashMap;

use claudius_git::changes::DiffMode;
use claudius_git::page::{Scope, Unsaved};
use claudius_git::types::CommitPrefixConfig;
use claudius_git::view::{GitEvent, GitScreen, Prefs};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    Styled as _, Subscription, div,
};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Git file page, while the route shows it: its workspace id
/// and its screen.
#[derive(Default)]
pub(crate) struct GitFileSlot {
    screen: Option<(String, Entity<GitScreen>, Subscription)>,
    /// The unsaved text of the pages left, by workspace (GF369).
    pub(crate) kept: HashMap<String, Unsaved>,
}

impl GitFileSlot {
    /// The page goes; its unsaved text stays.
    fn leave(&mut self, cx: &mut Context<Shell>) {
        if let Some((id, screen, _)) = self.screen.take()
            && let Some(kept) = screen.update(cx, |s, _| s.take_unsaved())
        {
            self.kept.insert(id, kept);
        }
    }
}

impl Shell {
    /// The Git file page's screen, while the route shows it.
    pub fn git_file_screen(&self) -> Option<Entity<GitScreen>> {
        self.git_file.screen.as_ref().map(|(_, s, _)| s.clone())
    }
}

/// The route's workspace (as the Git page scopes it), `?path=` and
/// `?mode=` (`parseMode`, page.tsx:23), when it's the file page of a
/// listed workspace, or of one the guard keeps: the page reads the route's
/// id (`pathSegment(usePathname(), 0)`, git/file/page.tsx:28), not
/// `activeId`, so on a workspace another client deleted it stays on it,
/// its status poll failing into the error banner over the last status
/// (GitFileWindow.tsx:72-77; U21p6b7). The guard keeps the id's last list
/// entry ([`crate::state::ShellState::chat_workspace`]).
fn wanted(shell: &Shell) -> Option<(Scope, String, Option<DiffMode>)> {
    let state = shell.state();
    let Route::Workspace {
        page: WorkspacePage::GitFile { path, mode },
        ..
    } = state.route()
    else {
        return None;
    };
    let w = state.chat_workspace()?;
    let scope = Scope {
        id: w.id.clone(),
        name: w.display_name(),
        root_path: w.root_path.clone(),
        commit_prefix: w
            .extra
            .get("commitPrefix")
            .and_then(CommitPrefixConfig::from_value),
    };
    Some((
        scope,
        path.clone(),
        mode.as_deref().and_then(DiffMode::parse),
    ))
}

/// Mounts, keeps or unmounts the page to match the route (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(git) = shell.git.clone() else {
        return;
    };
    let Some((scope, path, mode)) = wanted(shell) else {
        shell.git_file.leave(cx);
        return;
    };
    let theme = shell.theme;
    if let Some((id, screen, _)) = &shell.git_file.screen
        && *id == scope.id
    {
        let screen = screen.clone();
        screen.update(cx, |s, cx| s.sync_file(scope, &path, theme, cx));
        return;
    }
    shell.git_file.leave(cx);
    let data = git.read(cx).data();
    let prefs = Prefs::read(|k| shell.store.get(k).map(str::to_owned));
    let id = scope.id.clone();
    let screen = cx.new(|cx| GitScreen::file_page(data, scope, &path, mode, theme, prefs, cx));
    if shell
        .git_file
        .kept
        .get(&id)
        .is_some_and(|k| k.path() == path)
        && let Some(kept) = shell.git_file.kept.remove(&id)
    {
        screen.update(cx, |s, cx| s.restore(kept, cx));
    }
    // Its one ask is the Unified / Split choice: the file view has no
    // context menu and no keys, so none of the page's links.
    let sub = cx.subscribe(&screen, |this: &mut Shell, _, ev: &GitEvent, cx| {
        if let GitEvent::Store { key, value } = ev {
            this.store.set(key, value);
            // The Git page reads its toggles at its next mount, as
            // `useState(() => localStorage…)` does.
            if let Some(git) = this.git.clone() {
                let store = &this.store;
                git.update(cx, |s, _| s.load_prefs(|k| store.get(k).map(str::to_owned)));
            }
        }
    });
    shell.git_file.screen = Some((id, screen, sub));
}

/// The content area on the route: the page, or nothing while the
/// workspace list hasn't named its workspace (`WorkspaceIdGuard` renders
/// null until it does); `None` (the placeholder) without Git data.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    if let Some((_, screen, _)) = &shell.git_file.screen {
        return Some(screen.clone().into_any_element());
    }
    shell.git.as_ref().map(|_| {
        div()
            .debug_selector(|| "git-file-waiting".into())
            .flex_1()
            .into_any_element()
    })
}
