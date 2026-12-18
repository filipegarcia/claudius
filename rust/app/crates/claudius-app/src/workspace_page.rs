//! The Workspace settings route (U25): claudius-workspace-page's
//! [`WorkspaceScreen`] as the content area on `/<ws>/workspace`, once
//! [`Shell::set_workspace_page_data`] gave it data (the route draws its
//! placeholder without). Every status-line workspace switch and the tile
//! menu's "Workspace settings" land here.
//!
//! The screen is made on the first frame and told the route each frame:
//! the route's workspace as the list holds it (`useWorkspaces`' item), its
//! uploaded icon, and the directory picker's stored TCC acknowledgments
//! (`localStorage`'s `claudius.tcc.ack.v1`, shared with U24's dialogs).
//! Leaving the route unmounts the page. On the route or off it, it is also
//! told the shell's selected workspace (`select`, the TS's `activeId`): the
//! TS selects another one only on its way to a new document, which stops
//! a save or delete the page left in flight (U21p6b3). The shell's other
//! document loads, which keep the workspace, stop them too
//! ([`Shell::document_load`], U21p6b4). Its events run here: the Chat
//! link through the shell's history, a save's `refresh()` as a list
//! re-read, a delete as a re-read then `/`.

use std::sync::Arc;

use claudius_workspace_page::{PageEvent, RouteInfo, WorkspacePageData, WorkspaceScreen};
use claudius_workspaces_ui::types::{TCC_ACK_STORAGE_KEY, acked_json, read_acked};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Workspace settings page: its data, then its screen.
#[derive(Default)]
pub(crate) struct WorkspacePageSlot {
    data: Option<Arc<dyn WorkspacePageData>>,
    screen: Option<(Entity<WorkspaceScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Workspace settings page on `/<ws>/workspace`, over `data`
    /// (the screen is made on the next render).
    pub fn set_workspace_page_data(
        &mut self,
        data: Arc<dyn WorkspacePageData>,
        cx: &mut Context<Self>,
    ) {
        self.workspace_page = WorkspacePageSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Workspace settings page's screen, once made.
    pub fn workspace_screen(&self) -> Option<Entity<WorkspaceScreen>> {
        self.workspace_page.screen.as_ref().map(|(s, _)| s.clone())
    }

    /// The window loads a new document that keeps the workspace (U21p6b4):
    /// the Workspace page on screen and every page it left stop at once
    /// ([`WorkspaceScreen::document_loaded`]). The arrivals that are hard
    /// navigations in the TS call it: a scheduled-run notification's and a
    /// cross-workspace jump's `location.assign` (NotificationsProvider.tsx:185,
    /// :189; `crate::notifications`), a community toast's `/community`
    /// (use-community-notifications.ts:559, :695; `crate::os_notifications`),
    /// the chat's `location.assign` ("Open anyway", use-session.ts:5650;
    /// `ChatEffect::AssignUrl`) and the long-context panel's Restart
    /// (`location.reload()`, LongContextCreditsPanel.tsx:64). A client-side
    /// route change doesn't.
    pub(crate) fn document_load(&mut self, cx: &mut Context<Self>) {
        if let Some((s, _)) = &self.workspace_page.screen {
            s.update(cx, |s, cx| s.document_loaded(cx));
        }
    }

    /// `refresh()`: re-reads the workspace list, then opens `url`.
    fn reread_workspaces(&mut self, url: Option<&'static str>, cx: &mut Context<Self>) {
        let fut = self.data.workspaces();
        cx.spawn(async move |this, cx| {
            let Ok(list) = fut.await else {
                return;
            };
            this.update(cx, |this, cx| {
                let effects = this.state.workspaces_loaded(list);
                this.load_icons(cx);
                this.run(effects, cx);
                if let Some(url) = url {
                    this.open_url(url, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// Makes the screen if it's due and tells it the route and the selected
/// workspace (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.workspace_page.data.clone() else {
        return;
    };
    let screen = match &shell.workspace_page.screen {
        Some((s, _)) => s.clone(),
        None => {
            let screen = cx.new(|cx| WorkspaceScreen::new(data, cx));
            let sub = cx.subscribe(
                &screen,
                |this: &mut Shell, _, ev: &PageEvent, cx| match ev {
                    PageEvent::Navigate(url) => this.open_url(url, cx),
                    PageEvent::Refresh => this.reread_workspaces(None, cx),
                    PageEvent::Deleted => this.reread_workspaces(Some("/"), cx),
                    PageEvent::Acked(v) => this.store.set(TCC_ACK_STORAGE_KEY, &acked_json(v)),
                },
            );
            shell.workspace_page.screen = Some((screen.clone(), sub));
            screen
        }
    };
    let info = match shell.state.route() {
        Route::Workspace {
            id,
            page: WorkspacePage::Workspace,
        } => Some(RouteInfo {
            workspace: shell
                .state
                .workspaces()
                .iter()
                .find(|w| &w.id == id)
                .and_then(|w| serde_json::to_value(w).ok()),
            current_image: shell.icon_image(id),
            acked: read_acked(shell.store.get(TCC_ACK_STORAGE_KEY)),
        }),
        _ => None,
    };
    // Off the page too: a switch there stops what the page left running
    // (U21p6b3).
    let selected = shell.state.active_workspace().map(|w| w.id.clone());
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(info, selected.as_deref(), theme, cx));
}

/// The content area on the Workspace route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .workspace_page
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
