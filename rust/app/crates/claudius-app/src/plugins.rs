//! The Plugins route (U13p): claudius-plugins' [`PluginsScreen`] as the
//! content area on `/plugins`, once [`Shell::set_plugins_data`] gave it
//! data (the route draws its placeholder without). Each frame the screen
//! is told the active workspace's root (`useActiveCwd()`: nothing until
//! the workspaces arrive, `""` without one; `None` off the route, which
//! unmounts the page, as leaving the React route does). The root alone,
//! not the workspace: the TS never loads `/plugins` anew for another
//! workspace (every `select` names a route away from it), so a new root,
//! whether the active workspace's moved or another one became active,
//! keeps the page and runs its `[cwd]` effects again (U21p6i4). Its "Chat"
//! link goes through the shell's router, a homepage to the OS.

use std::sync::Arc;

use claudius_plugins::{PluginsData, PluginsEvent, PluginsScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::Route;
use crate::shell::Shell;

/// The shell's Plugins page: its screen, once it has data.
#[derive(Default)]
pub(crate) struct PluginsSlot {
    screen: Option<(Entity<PluginsScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Plugins page on `/plugins`, over `data`.
    pub fn set_plugins_data(&mut self, data: Arc<dyn PluginsData>, cx: &mut Context<Self>) {
        let screen = cx.new(|cx| PluginsScreen::new(data, cx));
        let sub = cx.subscribe(
            &screen,
            |this: &mut Shell, _, ev: &PluginsEvent, cx| match ev {
                PluginsEvent::Navigate(url) => this.open_url(url, cx),
                PluginsEvent::External(url) => {
                    crate::link_target::open(url, cx);
                }
            },
        );
        self.plugins = PluginsSlot {
            screen: Some((screen, sub)),
        };
        cx.notify();
    }

    /// The Plugins page's screen, when the shell has one.
    pub fn plugins_screen(&self) -> Option<Entity<PluginsScreen>> {
        self.plugins.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Tells the screen the active workspace's root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(screen) = shell.plugins_screen() else {
        return;
    };
    let state = shell.state();
    let cwd = match state.route() {
        Route::Plugins if state.is_listed() => Some(
            state
                .active_workspace()
                .map(|w| w.root_path.clone())
                .unwrap_or_default(),
        ),
        _ => None,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(cwd, theme, cx));
}

/// The content area on the Plugins route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .plugins
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
