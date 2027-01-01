//! The Files route (U12c): claudius-files' [`FilesScreen`] as the content
//! area on `/<ws>/files`, once [`Shell::set_files_data`] gave it data (the
//! route draws its placeholder without). The screen is made on the first
//! frame (its inputs need the window), told the route each frame, and its
//! asks run here: `router.replace` and links through the shell's history,
//! `localStorage` writes into the shell's store. The page reads the
//! route's workspace, never `activeId` (U21p6b11): on a workspace the guard
//! keeps once the list drops it (another client's delete, U21p6i6) it
//! stays, under the route's pathname, with no workspace: "No active
//! workspace.", the open file and its draft dropped, nothing read or
//! written. A new root of its workspace (another client's move) keeps the
//! page and its open file (U21p6b10), and any other change to the list
//! ([`crate::state::ShellState::workspaces_stamp`]) reads its roots again,
//! as `active` is a new object then (U21p6b12).

use std::sync::Arc;

use claudius_files::{FilesData, FilesEvent, FilesScreen, last_open, view::RouteInfo};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription, Window};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Files page: its data, then its screen.
#[derive(Default)]
pub(crate) struct FilesSlot {
    data: Option<Arc<dyn FilesData>>,
    screen: Option<(Entity<FilesScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Files page on `/<ws>/files`, over `data` (the screen is
    /// made on its first visit).
    pub fn set_files_data(&mut self, data: Arc<dyn FilesData>, cx: &mut Context<Self>) {
        self.files = FilesSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Files page's screen, once shown.
    pub fn files_screen(&self) -> Option<Entity<FilesScreen>> {
        self.files.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Makes the screen on the page's first visit and tells it the route (each frame).
pub(crate) fn sync(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(data) = shell.files.data.clone() else {
        return;
    };
    let screen = match &shell.files.screen {
        Some((s, _)) => s.clone(),
        None if !shell.on_page(|p| matches!(p, WorkspacePage::Files { .. })) => return,
        None => {
            let screen = cx.new(|cx| FilesScreen::new(data, window, cx));
            let sub = cx.subscribe(
                &screen,
                |this: &mut Shell, _, ev: &FilesEvent, cx| match ev {
                    FilesEvent::ReplaceUrl(url) => {
                        this.update_state(cx, |s| s.replace_location(url));
                    }
                    FilesEvent::OpenUrl(url) => this.open_url(url, cx),
                    FilesEvent::Store { key, value } => match value {
                        Some(v) => this.store.set(key, v),
                        None => this.store.remove(key),
                    },
                },
            );
            shell.files.screen = Some((screen.clone(), sub));
            screen
        }
    };
    let state = shell.state();
    let (on_files, root, path, line) = match state.route() {
        Route::Workspace {
            page: WorkspacePage::Files { root, path, line },
            ..
        } => (true, root.clone(), path.clone(), *line),
        _ => (false, None, None, None),
    };
    // The page reads the route's workspace (`routeWorkspace`,
    // files/page.tsx:72), never `activeId` (U21p6b11): none on a workspace
    // the list dropped that the guard keeps, under the route's pathname.
    // No route while the guard holds the page back: nothing is read.
    let page = state.page_workspace();
    let route = page.map(|p| p.route.to_owned());
    let workspace = page
        .and_then(|p| p.listed())
        .map(|w| (w.id.clone(), w.root_path.clone()));
    let last_open = workspace
        .as_ref()
        .and_then(|(id, _)| shell.store.get(&last_open::key_for(id)))
        .map(str::to_owned);
    let info = RouteInfo {
        on_files,
        workspace,
        list: state.workspaces_stamp(),
        root,
        path,
        line,
        last_open,
        theme: shell.theme,
    };
    screen.update(cx, |s, cx| s.sync_route_under(route, info, window, cx));
}

/// The content area on the Files route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .files
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
