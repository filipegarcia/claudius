//! The native self-updater in the shell (U19f, U30): claudius-updater's
//! [`Updater`], which main.rs builds over the real updater
//! (`NativeOps::from_process()`: armed only from a `.app` bundle on macOS
//! and never with `CLAUDIUS_UPDATER_DISABLED=1`).
//!
//! [`Shell::set_updater`] keeps it and runs `useElectronUpdater`'s mount
//! check: the app's first (and only) window gets it once, so the feed is
//! checked once per launch (the `UpdaterBanner` in `app/layout.tsx` mounts
//! once). Each frame the Settings page is handed the same updater for its
//! "Self-update" card. An apply that starts the swap quits through GPUI
//! (the updater's own `cx.quit()`), so the app's quit hooks run as on
//! Cmd-Q.
//!
//! The same updater drives the banner under the title bar (U30,
//! [`UpdaterBanner`]: `UpdaterBanner`'s packaged-app branch) and the
//! update modal it opens, drawn in the `z-50` layer before "What's new"
//! (the modal is the banner's child in app/layout.tsx, which mounts the
//! banner before `WhatsNewWindow`). The `manual-download` version its
//! close button dismisses is kept in the [`LocalStore`] under
//! [`UPDATE_DISMISS_KEY`] (`localStorage` in the TS) and read back when the
//! banner is made; its GitHub links open as the app's other external
//! links do. The modal's "What's new" list reads
//! [`Shell::set_updater_changelog`]'s source (the engine's
//! `GET /api/updater/changelog`).
//!
//! [`LocalStore`]: crate::store::LocalStore

use std::sync::Arc;

use claudius_updater::{BannerEvent, ChangelogData, UPDATE_DISMISS_KEY, Updater, UpdaterBanner};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement as _, Subscription};

use crate::chat_window::DetachedChatWindow;
use crate::shell::Shell;

/// The shell's updater, once main.rs gave it one, and its banner.
#[derive(Default)]
pub(crate) struct UpdaterSlot {
    updater: Option<Entity<Updater>>,
    banner: Option<(Entity<UpdaterBanner>, Subscription)>,
    changelog: Option<Arc<dyn ChangelogData>>,
}

/// `CLAUDIUS_VERSION`: the running build's version, bare.
fn current_version() -> &'static str {
    crate::ui::VERSION_DISPLAY.trim_start_matches('v')
}

impl Shell {
    /// Keeps the app's updater, runs its mount check (once per updater,
    /// however often this is called) and makes its banner.
    pub fn set_updater(&mut self, updater: Entity<Updater>, cx: &mut Context<Self>) {
        updater.update(cx, |u, cx| u.mount(cx));
        let same = self
            .updater
            .updater
            .as_ref()
            .is_some_and(|u| u.entity_id() == updater.entity_id());
        if !same {
            self.updater.banner = Some(make_banner(self, updater.clone(), cx));
            self.updater.updater = Some(updater);
            let windows: Vec<_> = self.detached_windows().values().cloned().collect();
            for w in windows {
                give_banner(self, &w.view, cx);
            }
        }
        sync(self, cx);
        cx.notify();
    }

    /// The app's updater, when the shell has one.
    pub fn updater(&self) -> Option<&Entity<Updater>> {
        self.updater.updater.as_ref()
    }

    /// The banner under the title bar, once the shell has an updater.
    pub fn updater_banner(&self) -> Option<&Entity<UpdaterBanner>> {
        self.updater.banner.as_ref().map(|(b, _)| b)
    }

    /// Where the update modal's "What's new" list comes from.
    pub fn set_updater_changelog(&mut self, data: Arc<dyn ChangelogData>, cx: &mut Context<Self>) {
        self.updater.changelog = Some(data.clone());
        if let Some((banner, _)) = &self.updater.banner {
            banner.update(cx, |b, cx| b.set_changelog_data(data.clone(), cx));
        }
        for w in self.detached_windows().values() {
            if let Some(banner) = w.view.read(cx).updater_banner().cloned() {
                banner.update(cx, |b, cx| b.set_changelog_data(data.clone(), cx));
            }
        }
    }
}

/// A pop-out's own banner over the app's updater (GF572): every window of the
/// web has one. No second mount check.
pub(crate) fn give_banner(
    shell: &Shell,
    window: &Entity<DetachedChatWindow>,
    cx: &mut Context<Shell>,
) {
    if let Some(updater) = shell.updater().cloned() {
        let banner = make_banner(shell, updater, cx);
        window.update(cx, |w, cx| w.set_updater_banner(banner, cx));
    }
}

/// The banner over `updater`, with the stored dismissed version, and the
/// subscription that stores the next one and opens its links.
fn make_banner(
    shell: &Shell,
    updater: Entity<Updater>,
    cx: &mut Context<Shell>,
) -> (Entity<UpdaterBanner>, Subscription) {
    let dismissed = shell.store.get(UPDATE_DISMISS_KEY).map(str::to_owned);
    let theme = shell.theme;
    let data = shell.updater.changelog.clone();
    let banner = cx.new(|cx| {
        let mut b = UpdaterBanner::new(updater, current_version(), dismissed, theme, cx);
        if let Some(data) = data {
            b.set_changelog_data(data, cx);
        }
        b
    });
    let sub = cx.subscribe(
        &banner,
        |this: &mut Shell, _, ev: &BannerEvent, cx| match ev {
            BannerEvent::DismissVersion(v) => this.store.set(UPDATE_DISMISS_KEY, v),
            BannerEvent::External(url) => {
                crate::link_target::open(url, cx);
            }
        },
    );
    (banner, sub)
}

/// Hands the Settings page the updater (each frame; a no-op once it has
/// it), and the banner the shell's palette.
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some((banner, _)) = &shell.updater.banner {
        let theme = shell.theme;
        banner.update(cx, |b, cx| b.set_theme(theme, cx));
    }
    let (Some(updater), Some(screen)) = (shell.updater().cloned(), shell.settings.clone()) else {
        return;
    };
    screen.update(cx, |s, cx| s.set_updater(updater, cx));
}

/// The banner, under the title bar (an empty row when it shows nothing).
pub(crate) fn banner_element(shell: &Shell) -> Option<AnyElement> {
    shell
        .updater
        .banner
        .as_ref()
        .map(|(b, _)| b.clone().into_any_element())
}

/// The update modal over the shell, while the banner shows it.
pub(crate) fn modal_element(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let (banner, _) = shell.updater.banner.as_ref()?;
    banner.read(cx).modal(cx).map(|m| m.into_any_element())
}
