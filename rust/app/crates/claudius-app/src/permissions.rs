//! The Permissions route (U13g): claudius-permissions' [`PermissionsScreen`]
//! as the content area on `/<ws>/permissions`, once
//! [`Shell::set_permissions_data`] gave it data (the route draws its
//! placeholder without). Each frame the screen is told the route's workspace
//! and its root (`useActiveCwd`, which the page sends as the rules' `?cwd=`
//! and saves' `cwd`, U13g2, and uses to find the live session whose
//! denials it shows): another workspace is a new page, even over the
//! same root (U21p6i1), and a new root under the same workspace (its
//! `rootPath` moved by another client, seen at the shell's next list read)
//! keeps the page, reads the rules and looks the session up again
//! (U21p6i2, U13g2). `None` elsewhere
//! unmounts the page, as leaving the React route does, and so does a
//! workspace the list doesn't hold while `WorkspaceIdGuard` renders nothing
//! for it (components/nav/WorkspaceRedirects.tsx:183). One the guard keeps
//! once the list drops it (another client's delete, U21p6i6) keeps the page,
//! which then reads the active workspace's root, as `useActiveCwd` follows
//! `activeId` (U21p6b7). Its "Chat" link goes through the shell's router.

use std::sync::Arc;

use claudius_permissions::{PermissionsData, PermissionsEvent, PermissionsScreen, RouteInfo};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Permissions page: its data, then its screen.
#[derive(Default)]
pub(crate) struct PermissionsSlot {
    data: Option<Arc<dyn PermissionsData>>,
    screen: Option<(Entity<PermissionsScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Permissions page on `/<ws>/permissions`, over `data`.
    pub fn set_permissions_data(&mut self, data: Arc<dyn PermissionsData>, cx: &mut Context<Self>) {
        self.permissions = PermissionsSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Permissions page's screen, when the shell has one.
    pub fn permissions_screen(&self) -> Option<Entity<PermissionsScreen>> {
        self.permissions.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// The page's screen, made on its first visit.
fn make(
    shell: &mut Shell,
    data: Arc<dyn PermissionsData>,
    cx: &mut Context<Shell>,
) -> Entity<PermissionsScreen> {
    let screen = cx.new(|cx| PermissionsScreen::new(data, cx));
    let sub = cx.subscribe(
        &screen,
        |this: &mut Shell, _, ev: &PermissionsEvent, cx| match ev {
            PermissionsEvent::Navigate(url) => this.open_url(url, cx),
        },
    );
    shell.permissions.screen = Some((screen.clone(), sub));
    screen
}

/// Tells the screen the route's workspace and its root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let state = shell.state();
    // The route's page over `useActiveCwd()`: on a workspace the list
    // dropped that the guard keeps, the active workspace's root (U21p6b7).
    let route = match state.route() {
        Route::Workspace {
            page: WorkspacePage::Permissions,
            ..
        } => state.page_workspace().map(|p| RouteInfo {
            workspace: p.route.to_owned(),
            cwd: p.cwd(),
        }),
        _ => None,
    };
    let screen = match (&shell.permissions.screen, &shell.permissions.data) {
        (Some((s, _)), _) => s.clone(),
        (None, Some(data)) if shell.on_page(|p| matches!(p, WorkspacePage::Permissions)) => {
            make(shell, data.clone(), cx)
        }
        _ => return,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(route, theme, cx));
}

/// The content area on the Permissions route, when the shell has the
/// screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .permissions
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
