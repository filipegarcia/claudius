//! The Hooks route (U13e): claudius-hooks' [`HooksScreen`] as the content
//! area on `/<ws>/hooks`, once [`Shell::set_hooks_data`] gave it data (the
//! route draws its placeholder without). Each frame the screen is told the
//! route's workspace root (`None` elsewhere, which unmounts the page, as
//! leaving the React route does); its "Chat" link goes through the shell's
//! router.

use std::sync::Arc;

use claudius_hooks::{HooksData, HooksEvent, HooksScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Hooks page: its screen, once it has data.
#[derive(Default)]
pub(crate) struct HooksSlot {
    screen: Option<(Entity<HooksScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Hooks page on `/<ws>/hooks`, over `data`.
    pub fn set_hooks_data(&mut self, data: Arc<dyn HooksData>, cx: &mut Context<Self>) {
        let screen = cx.new(|cx| HooksScreen::new(data, cx));
        let sub = cx.subscribe(
            &screen,
            |this: &mut Shell, _, ev: &HooksEvent, cx| match ev {
                HooksEvent::Navigate(url) => this.open_url(url, cx),
            },
        );
        self.hooks = HooksSlot {
            screen: Some((screen, sub)),
        };
        cx.notify();
    }

    /// The Hooks page's screen, when the shell has one.
    pub fn hooks_screen(&self) -> Option<Entity<HooksScreen>> {
        self.hooks.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Tells the screen the route's workspace root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(screen) = shell.hooks_screen() else {
        return;
    };
    let state = shell.state();
    let cwd = match state.route() {
        Route::Workspace {
            id,
            page: WorkspacePage::Hooks,
        } => state
            .workspaces()
            .iter()
            .find(|w| &w.id == id)
            .map(|w| w.root_path.clone()),
        _ => None,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(cwd, theme, cx));
}

/// The content area on the Hooks route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .hooks
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
