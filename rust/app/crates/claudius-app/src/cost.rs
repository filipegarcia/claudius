//! The Cost route (U14a): claudius-cost's [`CostScreen`] as the content
//! area on `/<ws>/cost`, once [`Shell::set_cost_data`] gave it data (the
//! route draws its placeholder without). The screen is made on the first
//! frame, told the route each frame (the workspace and its `rootPath`, as
//! `useActiveCwd` reads it; leaving the route unmounts the page), and its
//! links run here: app routes through the shell's history, the Anthropic
//! dashboard in the browser.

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

/// Makes the screen if it's due and tells it the route (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.cost.data.clone() else {
        return;
    };
    let screen = match &shell.cost.screen {
        Some((s, _)) => s.clone(),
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
    let info = match state.route() {
        Route::Workspace {
            id,
            page: WorkspacePage::Cost,
        } => Some(RouteInfo {
            workspace: id.clone(),
            cwd: state
                .workspaces()
                .iter()
                .find(|w| &w.id == id)
                .map(|w| w.root_path.clone()),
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
