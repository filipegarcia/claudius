//! The MCP route (U13a): claudius-mcp's [`McpScreen`] as the content area on
//! `/<ws>/mcp`, once [`Shell::set_mcp_data`] gave it data (the route draws
//! its placeholder without). Each frame the screen is told the route's
//! workspace and its root (`useActiveCwd`): another workspace is a new page,
//! even over the same root, and a new root under the same workspace (its
//! `rootPath` moved by another client, seen at the shell's next list read)
//! keeps the page and runs its `[cwd]` effects again (U21p6i4). `None`
//! elsewhere unmounts the page, as leaving the React route does, and so does
//! a workspace the list doesn't hold, for which `WorkspaceIdGuard` renders
//! nothing (components/nav/WorkspaceRedirects.tsx:183). Its "Chat" link goes
//! through the shell's router.

use std::sync::Arc;

use claudius_mcp::{McpData, McpEvent, McpScreen, RouteInfo};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's MCP page: its screen, once it has data.
#[derive(Default)]
pub(crate) struct McpSlot {
    screen: Option<(Entity<McpScreen>, Subscription)>,
}

impl Shell {
    /// Puts the MCP page on `/<ws>/mcp`, over `data`.
    pub fn set_mcp_data(&mut self, data: Arc<dyn McpData>, cx: &mut Context<Self>) {
        let screen = cx.new(|cx| McpScreen::new(data, cx));
        let sub = cx.subscribe(&screen, |this: &mut Shell, _, ev: &McpEvent, cx| match ev {
            McpEvent::Navigate(url) => this.open_url(url, cx),
        });
        self.mcp = McpSlot {
            screen: Some((screen, sub)),
        };
        cx.notify();
    }

    /// The MCP page's screen, when the shell has one.
    pub fn mcp_screen(&self) -> Option<Entity<McpScreen>> {
        self.mcp.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Tells the screen the route's workspace and its root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(screen) = shell.mcp_screen() else {
        return;
    };
    let state = shell.state();
    let route = match state.route() {
        Route::Workspace {
            id,
            page: WorkspacePage::Mcp,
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

/// The content area on the MCP route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .mcp
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
