//! The Community route (U16a): claudius-community's [`CommunityScreen`] as
//! the content area on `/community`, once [`Shell::set_community_data`] gave
//! it data (the route draws its placeholder without). The screen is made on
//! the first frame, seeded from the shell's `localStorage` (the consent, the
//! nick, the last room and the message cache), and told each frame whether
//! the route shows it (leaving the route unmounts the page and closes its
//! stream; coming back mounts it again). Its `localStorage` writes go to the
//! shell's store, its links to the browser. The direct messages (U16b)
//! live inside the screen: a clicked nickname opens its thread there.

use std::sync::Arc;

use claudius_community::page::Local;
use claudius_community::{CommunityData, CommunityEvent, CommunityScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::Route;
use crate::shell::Shell;

/// The shell's Community page: its data, then its screen.
#[derive(Default)]
pub(crate) struct CommunitySlot {
    data: Option<Arc<dyn CommunityData>>,
    screen: Option<(Entity<CommunityScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Community page on `/community`, over `data` (the screen is
    /// made on the next render).
    pub fn set_community_data(&mut self, data: Arc<dyn CommunityData>, cx: &mut Context<Self>) {
        self.community = CommunitySlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Community page's screen, once made.
    pub fn community_screen(&self) -> Option<Entity<CommunityScreen>> {
        self.community.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Makes the screen if it's due and tells it the route (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.community.data.clone() else {
        return;
    };
    let screen = match &shell.community.screen {
        Some((s, _)) => s.clone(),
        None => {
            let local = Local::read(|k| shell.store.get(k).map(str::to_owned));
            let screen = cx.new(|cx| CommunityScreen::new(data, local, cx));
            let sub = cx.subscribe(
                &screen,
                |this: &mut Shell, _, ev: &CommunityEvent, cx| match ev {
                    CommunityEvent::Store { key, value } => match value {
                        Some(v) => this.store.set(key, v),
                        None => this.store.remove(key),
                    },
                    CommunityEvent::External(url) => {
                        crate::link_target::open(url, cx);
                    }
                    CommunityEvent::Alert(message) => this.alert(message.clone(), cx),
                    // The bell (U16c): the app-wide notifier flips it.
                    CommunityEvent::ToggleNotifications => {
                        crate::community_notifications::toggle(this, cx)
                    }
                },
            );
            shell.community.screen = Some((screen.clone(), sub));
            screen
        }
    };
    let shown = matches!(shell.state().route(), Route::Community);
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(shown, theme, cx));
}

/// The content area on the Community route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .community
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
