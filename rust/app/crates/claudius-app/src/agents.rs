//! The Agents route (U13d): claudius-agents-page's [`AgentsScreen`] as the
//! content area on `/<ws>/agents`, once [`Shell::set_agents_data`] gave it
//! data (the route draws its placeholder without). Each frame the screen is
//! told the route's workspace and its root (`useActiveCwd`): another
//! workspace is a new page, even over the same root, and a new root under the
//! same workspace (its `rootPath` moved by another client, seen at the
//! shell's next list read) keeps the page and runs its `[cwd]` code again
//! (U21p6i4). `None` elsewhere unmounts the page, as leaving the React route
//! does, and so does a workspace the list doesn't hold while
//! `WorkspaceIdGuard` renders nothing for it
//! (components/nav/WorkspaceRedirects.tsx:183). One the guard keeps once the
//! list drops it (another client's delete, U21p6i6) keeps the page, which
//! then reads the active workspace's root, as `useActiveCwd` follows
//! `activeId` (U21p6b7). Its "Chat" link goes through the shell's router.

use std::sync::Arc;

use claudius_agents_page::{AgentsData, AgentsEvent, AgentsScreen, RouteInfo};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Agents page: its data, then its screen.
#[derive(Default)]
pub(crate) struct AgentsSlot {
    data: Option<Arc<dyn AgentsData>>,
    screen: Option<(Entity<AgentsScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Agents page on `/<ws>/agents`, over `data`.
    pub fn set_agents_data(&mut self, data: Arc<dyn AgentsData>, cx: &mut Context<Self>) {
        self.agents = AgentsSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Agents page's screen, when the shell has one.
    pub fn agents_screen(&self) -> Option<Entity<AgentsScreen>> {
        self.agents.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// The page's screen, made on its first visit.
fn make(
    shell: &mut Shell,
    data: Arc<dyn AgentsData>,
    cx: &mut Context<Shell>,
) -> Entity<AgentsScreen> {
    let screen = cx.new(|cx| AgentsScreen::new(data, cx));
    let sub = cx.subscribe(
        &screen,
        |this: &mut Shell, _, ev: &AgentsEvent, cx| match ev {
            AgentsEvent::Navigate(url) => this.open_url(url, cx),
        },
    );
    shell.agents.screen = Some((screen.clone(), sub));
    screen
}

/// Tells the screen the route's workspace and its root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let state = shell.state();
    // The route's page over `useActiveCwd()`: on a workspace the list
    // dropped that the guard keeps, the active workspace's root (U21p6b7).
    let route = match state.route() {
        Route::Workspace {
            page: WorkspacePage::Agents,
            ..
        } => state.page_workspace().map(|p| RouteInfo {
            workspace: p.route.to_owned(),
            cwd: p.cwd(),
        }),
        _ => None,
    };
    let screen = match (&shell.agents.screen, &shell.agents.data) {
        (Some((s, _)), _) => s.clone(),
        (None, Some(data)) if shell.on_page(|p| matches!(p, WorkspacePage::Agents)) => {
            make(shell, data.clone(), cx)
        }
        _ => return,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(route, theme, cx));
}

/// The content area on the Agents route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .agents
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
