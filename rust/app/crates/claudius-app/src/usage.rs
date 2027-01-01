//! The Account route (U14b): claudius-usage's [`UsageScreen`] as the
//! content area on `/usage`, once [`Shell::set_usage_data`] gave it data
//! (the route draws its placeholder without). The screen is made on the
//! first frame and told each frame whether the route shows it (leaving the
//! route unmounts the page, coming back fetches everything again); its
//! links run here: app routes through the shell's history, the sign-in page
//! and the Anthropic dashboard in the browser. The URL's `#fragment` goes
//! with the route (`/usage#accounts` scrolls to the Accounts section,
//! U21p4).

use std::sync::Arc;

use claudius_usage::{UsageData, UsageEvent, UsageScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::Route;
use crate::shell::Shell;

/// The shell's Account page: its data, then its screen.
#[derive(Default)]
pub(crate) struct UsageSlot {
    data: Option<Arc<dyn UsageData>>,
    screen: Option<(Entity<UsageScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Account page on `/usage`, over `data` (the screen is made
    /// on the next render).
    pub fn set_usage_data(&mut self, data: Arc<dyn UsageData>, cx: &mut Context<Self>) {
        self.usage = UsageSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Account page's screen, once made.
    pub fn usage_screen(&self) -> Option<Entity<UsageScreen>> {
        self.usage.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Makes the screen on the page's first visit and tells it the route (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.usage.data.clone() else {
        return;
    };
    let screen = match &shell.usage.screen {
        Some((s, _)) => s.clone(),
        None if !shell.at(|r| matches!(r, Route::Usage)) => return,
        None => {
            let screen = cx.new(|cx| UsageScreen::new(data, cx));
            let sub = cx.subscribe(
                &screen,
                |this: &mut Shell, _, ev: &UsageEvent, cx| match ev {
                    UsageEvent::Navigate(url) => this.open_url(url, cx),
                    UsageEvent::External(url) => {
                        crate::link_target::open(url, cx);
                    }
                },
            );
            shell.usage.screen = Some((screen.clone(), sub));
            screen
        }
    };
    let state = shell.state();
    let shown = matches!(state.route(), Route::Usage);
    // The URL's `#fragment` while the route shows the page: `#accounts`
    // (the auth and token panels' "Open accounts") scrolls to Accounts.
    let hash = state.hash().filter(|_| shown).map(str::to_owned);
    let theme = shell.theme;
    screen.update(cx, |s, cx| {
        s.sync(shown, theme, cx);
        s.sync_hash(hash.as_deref(), cx);
    });
}

/// The content area on the Account route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .usage
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
