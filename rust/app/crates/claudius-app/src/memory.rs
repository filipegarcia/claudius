//! The Memory route (U13f): claudius-memory's [`MemoryScreen`] as the content
//! area on `/<ws>/memory`, once [`Shell::set_memory_data`] gave it data (the
//! route draws its placeholder without). Each frame the screen is told the
//! route's workspace and its root (`useActiveCwd`): another workspace is a
//! new page, even over the same root, and a new root under the same workspace
//! (its `rootPath` moved by another client, seen at the shell's next list
//! read) keeps the page and runs its `[cwd]` effects again (U21p6i4). `None`
//! elsewhere unmounts the page, as leaving the React route does, and so does
//! a workspace the list doesn't hold while `WorkspaceIdGuard` renders nothing
//! for it (components/nav/WorkspaceRedirects.tsx:183). One the guard keeps
//! once the list drops it (another client's delete, U21p6i6) keeps the page,
//! which then reads the active workspace's root, as `useActiveCwd` follows
//! `activeId` (U21p6b7). Its "Chat" link goes through the shell's router.

use std::sync::Arc;

use claudius_memory::types::CONFIG_DIR_NOTICE_STORAGE_KEY;
use claudius_memory::{MemoryData, MemoryEvent, MemoryScreen, RouteInfo};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Memory page: its data, then its screen.
#[derive(Default)]
pub(crate) struct MemorySlot {
    data: Option<Arc<dyn MemoryData>>,
    screen: Option<(Entity<MemoryScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Memory page on `/<ws>/memory`, over `data`.
    pub fn set_memory_data(&mut self, data: Arc<dyn MemoryData>, cx: &mut Context<Self>) {
        self.memory = MemorySlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Memory page's screen, when the shell has one.
    pub fn memory_screen(&self) -> Option<Entity<MemoryScreen>> {
        self.memory.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// The page's screen, made on its first visit.
fn make(
    shell: &mut Shell,
    data: Arc<dyn MemoryData>,
    cx: &mut Context<Shell>,
) -> Entity<MemoryScreen> {
    let dismissed = shell
        .store
        .get(CONFIG_DIR_NOTICE_STORAGE_KEY)
        .map(str::to_owned);
    let screen = cx.new(|cx| {
        let mut s = MemoryScreen::new(data, cx);
        s.set_dismissed_config_dir(dismissed, cx);
        s
    });
    let sub = cx.subscribe(
        &screen,
        |this: &mut Shell, _, ev: &MemoryEvent, cx| match ev {
            MemoryEvent::Navigate(url) => this.open_url(url, cx),
            MemoryEvent::DismissConfigDirNotice(dir) => {
                this.store.set(CONFIG_DIR_NOTICE_STORAGE_KEY, dir);
            }
        },
    );
    shell.memory.screen = Some((screen.clone(), sub));
    screen
}

/// Tells the screen the route's workspace and its root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let state = shell.state();
    // The route's page over `useActiveCwd()`: on a workspace the list
    // dropped that the guard keeps, the active workspace's root (U21p6b7).
    let route = match state.route() {
        Route::Workspace {
            page: WorkspacePage::Memory,
            ..
        } => state.page_workspace().map(|p| RouteInfo {
            workspace: p.route.to_owned(),
            cwd: p.cwd(),
        }),
        _ => None,
    };
    let screen = match (&shell.memory.screen, &shell.memory.data) {
        (Some((s, _)), _) => s.clone(),
        (None, Some(data)) if shell.on_page(|p| matches!(p, WorkspacePage::Memory)) => {
            make(shell, data.clone(), cx)
        }
        _ => return,
    };
    let theme = shell.theme;
    let dismissed = shell
        .store
        .get(CONFIG_DIR_NOTICE_STORAGE_KEY)
        .map(str::to_owned);
    screen.update(cx, |s, cx| {
        s.set_dismissed_config_dir(dismissed, cx);
        s.sync(route, theme, cx);
    });
}

/// The content area on the Memory route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .memory
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
