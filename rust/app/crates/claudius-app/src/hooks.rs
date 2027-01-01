//! The Hooks route (U13e): claudius-hooks' [`HooksScreen`] as the content
//! area on `/<ws>/hooks`, once [`Shell::set_hooks_data`] gave it data (the
//! route draws its placeholder without). Each frame the screen is told the
//! route's workspace and its root (`useActiveCwd`, the cwd `useHooks` reads
//! for): another workspace is a new page, even over the same root (U21p6i1),
//! and a new root under the same workspace (its `rootPath` moved by another
//! client, seen at the shell's next list read) keeps the page and reads the
//! hooks again (U21p6i2). `None` elsewhere unmounts the page, as leaving the
//! React route does, and so does a workspace the list doesn't hold while
//! `WorkspaceIdGuard` renders nothing for it
//! (components/nav/WorkspaceRedirects.tsx:183). One the guard keeps once the
//! list drops it (another client's delete, U21p6i6) keeps the page, which
//! then reads the active workspace's root, as `useActiveCwd` follows
//! `activeId` (U21p6b7). Its "Chat" link goes through the shell's router.

use std::sync::Arc;

use claudius_hooks::{HooksData, HooksEvent, HooksScreen, RouteInfo};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Hooks page: its data, then its screen.
#[derive(Default)]
pub(crate) struct HooksSlot {
    data: Option<Arc<dyn HooksData>>,
    screen: Option<(Entity<HooksScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Hooks page on `/<ws>/hooks`, over `data`.
    pub fn set_hooks_data(&mut self, data: Arc<dyn HooksData>, cx: &mut Context<Self>) {
        self.hooks = HooksSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Hooks page's screen, when the shell has one.
    pub fn hooks_screen(&self) -> Option<Entity<HooksScreen>> {
        self.hooks.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// The page's screen, made on its first visit.
fn make(
    shell: &mut Shell,
    data: Arc<dyn HooksData>,
    cx: &mut Context<Shell>,
) -> Entity<HooksScreen> {
    let screen = cx.new(|cx| HooksScreen::new(data, cx));
    let sub = cx.subscribe(
        &screen,
        |this: &mut Shell, _, ev: &HooksEvent, cx| match ev {
            HooksEvent::Navigate(url) => this.open_url(url, cx),
        },
    );
    shell.hooks.screen = Some((screen.clone(), sub));
    screen
}

/// Tells the screen the route's workspace and its root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let state = shell.state();
    // The route's page over `useActiveCwd()`: on a workspace the list
    // dropped that the guard keeps, the active workspace's root (U21p6b7).
    let route = match state.route() {
        Route::Workspace {
            page: WorkspacePage::Hooks,
            ..
        } => state.page_workspace().map(|p| RouteInfo {
            workspace: p.route.to_owned(),
            cwd: p.cwd(),
        }),
        _ => None,
    };
    let screen = match (&shell.hooks.screen, &shell.hooks.data) {
        (Some((s, _)), _) => s.clone(),
        (None, Some(data)) if shell.on_page(|p| matches!(p, WorkspacePage::Hooks)) => {
            make(shell, data.clone(), cx)
        }
        _ => return,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(route, theme, cx));
}

/// The content area on the Hooks route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .hooks
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
