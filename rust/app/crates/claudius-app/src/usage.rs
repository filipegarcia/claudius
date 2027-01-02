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
    active: ActiveAccount,
}

/// `activeAccountLabel` (WorkspaceSwitcher.tsx): the account in use, for the
/// rail's tile (GF131).
#[derive(Default)]
struct ActiveAccount {
    label: Option<String>,
    /// Whether the last read was made on `/usage`: going there and leaving
    /// read again, as an account is switched only there.
    asked_on_usage: Option<bool>,
    read: u64,
}

impl Shell {
    /// Puts the Account page on `/usage`, over `data` (the screen is made
    /// on the next render).
    pub fn set_usage_data(&mut self, data: Arc<dyn UsageData>, cx: &mut Context<Self>) {
        self.usage = UsageSlot {
            data: Some(data),
            ..Default::default()
        };
        cx.notify();
    }

    /// The Account page's screen, once made.
    pub fn usage_screen(&self) -> Option<Entity<UsageScreen>> {
        self.usage.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Reads the account in use when it may have changed. A failed read keeps the
/// last label.
fn read_active(shell: &mut Shell, data: &dyn UsageData, on_usage: bool, cx: &mut Context<Shell>) {
    let active = &mut shell.usage.active;
    if active.asked_on_usage.replace(on_usage) == Some(on_usage) {
        return;
    }
    active.read += 1;
    let read = active.read;
    let accounts = data.accounts();
    cx.spawn(async move |this, cx| {
        let Ok(Some(state)) = accounts.await else {
            return;
        };
        let _ = this.update(cx, |this, cx| {
            let active = &mut this.usage.active;
            if active.read != read {
                return;
            }
            let id = state.active_profile_id.as_deref();
            let profile = state.profiles.iter().find(|p| Some(p.id.as_str()) == id);
            let label = profile.map(|p| p.label.clone()).filter(|l| !l.is_empty());
            if active.label != label {
                active.label = label;
                cx.notify();
            }
        });
    })
    .detach();
}

/// The Account tile's name and tooltip.
pub(crate) fn tile_label(shell: &Shell) -> String {
    match &shell.usage.active.label {
        Some(label) => format!("Account \u{2014} {label}"),
        None => "Account".into(),
    }
}

/// The initial of the account in use on the tile (`systemtile-corner-char`).
pub(crate) fn tile_initial(shell: &Shell, c: &crate::ui::Colors) -> Option<AnyElement> {
    let label = shell.usage.active.label.as_deref()?;
    let first = label.trim().chars().next()?;
    Some(crate::notifications::corner_char(
        first.to_uppercase().to_string(),
        c.accent,
        c.background,
    ))
}

/// Makes the screen if it's due and tells it the route (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.usage.data.clone() else {
        return;
    };
    let on_usage = matches!(shell.state().route(), Route::Usage);
    read_active(shell, &*data, on_usage, cx);
    let screen = match &shell.usage.screen {
        Some((s, _)) => s.clone(),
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
    let shown = on_usage;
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
