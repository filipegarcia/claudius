//! The Agents route (U13d): claudius-agents-page's [`AgentsScreen`] as the
//! content area on `/<ws>/agents`, once [`Shell::set_agents_data`] gave it
//! data (the route draws its placeholder without). Each frame the screen
//! is told the route's workspace and its root (`useActiveCwd`): another
//! workspace is a new page, even over the same root, and a new root under
//! the same workspace (its `rootPath` moved by another client, seen at the
//! shell's next list read) keeps the page and runs its `[cwd]` code again
//! (U21p6i4). `None` elsewhere unmounts the page, as leaving the React
//! route does, and so does a workspace the list doesn't hold, for which
//! `WorkspaceIdGuard` renders nothing
//! (components/nav/WorkspaceRedirects.tsx:183). Its "Chat" link goes
//! through the shell's router.

use std::sync::Arc;

use claudius_agents_page::{AgentsData, AgentsEvent, AgentsScreen, RouteInfo};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Agents page: its screen, once it has data.
#[derive(Default)]
pub(crate) struct AgentsSlot {
    screen: Option<(Entity<AgentsScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Agents page on `/<ws>/agents`, over `data`.
    pub fn set_agents_data(&mut self, data: Arc<dyn AgentsData>, cx: &mut Context<Self>) {
        let screen = cx.new(|cx| AgentsScreen::new(data, cx));
        let sub = cx.subscribe(
            &screen,
            |this: &mut Shell, _, ev: &AgentsEvent, cx| match ev {
                AgentsEvent::Navigate(url) => this.open_url(url, cx),
            },
        );
        self.agents = AgentsSlot {
            screen: Some((screen, sub)),
        };
        cx.notify();
    }

    /// The Agents page's screen, when the shell has one.
    pub fn agents_screen(&self) -> Option<Entity<AgentsScreen>> {
        self.agents.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Tells the screen the route's workspace and its root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(screen) = shell.agents_screen() else {
        return;
    };
    let state = shell.state();
    let route = match state.route() {
        Route::Workspace {
            id,
            page: WorkspacePage::Agents,
        } => state
            .workspaces()
            .iter()
            .find(|w| &w.id == id)
            .map(|w| RouteInfo {
                workspace: id.clone(),
                cwd: w.root_path.clone(),
            }),
        _ => None,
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
