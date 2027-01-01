//! The Keybindings route (U13h): claudius-keybindings' [`KeybindingsScreen`]
//! as the content area on `/<ws>/keybindings`, once
//! [`Shell::set_keybindings_data`] gave it data (the route draws its
//! placeholder without). The CLI's `~/.claude/keybindings.json`, not the
//! app's own shortcuts (`shortcuts.rs`). Each frame the screen is told the
//! route's workspace (`None` elsewhere, which unmounts the page, as leaving
//! the React route does); its "Chat" link goes through the shell's router.

use std::sync::Arc;

use claudius_keybindings::{KeybindingsData, KeybindingsEvent, KeybindingsScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Keybindings page: its data, then its screen.
#[derive(Default)]
pub(crate) struct KeybindingsSlot {
    data: Option<Arc<dyn KeybindingsData>>,
    screen: Option<(Entity<KeybindingsScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Keybindings page on `/<ws>/keybindings`, over `data`.
    pub fn set_keybindings_data(&mut self, data: Arc<dyn KeybindingsData>, cx: &mut Context<Self>) {
        self.keybindings = KeybindingsSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Keybindings page's screen, when the shell has one.
    pub fn keybindings_screen(&self) -> Option<Entity<KeybindingsScreen>> {
        self.keybindings.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// The page's screen, made on its first visit.
fn make(
    shell: &mut Shell,
    data: Arc<dyn KeybindingsData>,
    cx: &mut Context<Shell>,
) -> Entity<KeybindingsScreen> {
    let screen = cx.new(|cx| KeybindingsScreen::new(data, cx));
    let sub = cx.subscribe(
        &screen,
        |this: &mut Shell, _, ev: &KeybindingsEvent, cx| match ev {
            KeybindingsEvent::Navigate(url) => this.open_url(url, cx),
        },
    );
    shell.keybindings.screen = Some((screen.clone(), sub));
    screen
}

/// Tells the screen the route's workspace (each frame). Not while the
/// guard asks about it (U21p6i3): the page isn't mounted until the answer
/// lets it through (WorkspaceRedirects.tsx:183).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let workspace = match shell.state().route() {
        Route::Workspace {
            id,
            page: WorkspacePage::Keybindings,
        } if !shell.state().is_checking_workspace() => Some(id.clone()),
        _ => None,
    };
    let screen = match (&shell.keybindings.screen, &shell.keybindings.data) {
        (Some((s, _)), _) => s.clone(),
        (None, Some(data)) if shell.on_page(|p| matches!(p, WorkspacePage::Keybindings)) => {
            make(shell, data.clone(), cx)
        }
        _ => return,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(workspace, theme, cx));
}

/// The content area on the Keybindings route, when the shell has the
/// screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .keybindings
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
