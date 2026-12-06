//! The Memory route (U13f): claudius-memory's [`MemoryScreen`] as the
//! content area on `/<ws>/memory`, once [`Shell::set_memory_data`] gave it
//! data (the route draws its placeholder without). Each frame the screen
//! is told the route's workspace root (`None` elsewhere, which unmounts
//! the page, as leaving the React route does); its "Chat" link goes
//! through the shell's router.

use std::sync::Arc;

use claudius_memory::{MemoryData, MemoryEvent, MemoryScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Memory page: its screen, once it has data.
#[derive(Default)]
pub(crate) struct MemorySlot {
    screen: Option<(Entity<MemoryScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Memory page on `/<ws>/memory`, over `data`.
    pub fn set_memory_data(&mut self, data: Arc<dyn MemoryData>, cx: &mut Context<Self>) {
        let screen = cx.new(|cx| MemoryScreen::new(data, cx));
        let sub = cx.subscribe(
            &screen,
            |this: &mut Shell, _, ev: &MemoryEvent, cx| match ev {
                MemoryEvent::Navigate(url) => this.open_url(url, cx),
            },
        );
        self.memory = MemorySlot {
            screen: Some((screen, sub)),
        };
        cx.notify();
    }

    /// The Memory page's screen, when the shell has one.
    pub fn memory_screen(&self) -> Option<Entity<MemoryScreen>> {
        self.memory.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Tells the screen the route's workspace root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(screen) = shell.memory_screen() else {
        return;
    };
    let state = shell.state();
    let cwd = match state.route() {
        Route::Workspace {
            id,
            page: WorkspacePage::Memory,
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

/// The content area on the Memory route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .memory
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
