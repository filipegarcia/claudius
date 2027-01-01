//! The Cost route (U14a): claudius-cost's [`CostScreen`] as the content
//! area on `/<ws>/cost`, once [`Shell::set_cost_data`] gave it data (the
//! route draws its placeholder without). The screen is made on the first
//! frame, told the route each frame (the workspace and its `rootPath`, as
//! `useActiveCwd` reads it; leaving the route unmounts the page, and so
//! does a workspace the list doesn't hold while `WorkspaceIdGuard` renders
//! nothing for it), and its links run here: app routes through the shell's
//! history, the Anthropic dashboard in the browser. On a workspace the
//! guard keeps once the list drops it (another client's delete, U21p6i6)
//! the page stays and reads the active workspace's costs, as
//! `useActiveCwd` follows `activeId` (U21p6b7).

use std::sync::Arc;

use claudius_cost::{CostData, CostEvent, CostScreen, RouteInfo};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Cost page: its data, then its screen.
#[derive(Default)]
pub(crate) struct CostSlot {
    data: Option<Arc<dyn CostData>>,
    screen: Option<(Entity<CostScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Cost page on `/<ws>/cost`, over `data` (the screen is made
    /// on the next render).
    pub fn set_cost_data(&mut self, data: Arc<dyn CostData>, cx: &mut Context<Self>) {
        self.cost = CostSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Cost page's screen, once made.
    pub fn cost_screen(&self) -> Option<Entity<CostScreen>> {
        self.cost.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Makes the screen on the page's first visit and tells it the route (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.cost.data.clone() else {
        return;
    };
    let screen = match &shell.cost.screen {
        Some((s, _)) => s.clone(),
        None if !shell.on_page(|p| matches!(p, WorkspacePage::Cost)) => return,
        None => {
            let screen = cx.new(|cx| CostScreen::new(data, cx));
            let sub = cx.subscribe(
                &screen,
                |this: &mut Shell, _, ev: &CostEvent, cx| match ev {
                    CostEvent::Navigate(url) => this.open_url(url, cx),
                    CostEvent::External(url) => {
                        crate::link_target::open(url, cx);
                    }
                },
            );
            shell.cost.screen = Some((screen.clone(), sub));
            screen
        }
    };
    let state = shell.state();
    // The route's page over `useActiveCwd()` (never `null` here: the list
    // has loaded once a page renders): on a workspace the list dropped
    // that the guard keeps, the active workspace's root (U21p6b7). Nothing
    // while the guard renders nothing.
    let info = match state.route() {
        Route::Workspace {
            page: WorkspacePage::Cost,
            ..
        } => state.page_workspace().map(|p| RouteInfo {
            workspace: p.route.to_owned(),
            cwd: Some(p.cwd()),
        }),
        _ => None,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(info, theme, cx));
}

/// The content area on the Cost route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .cost
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
