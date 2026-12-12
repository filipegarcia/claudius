//! The native self-updater in the shell (U19f): claudius-updater's
//! [`Updater`], which main.rs builds over the real updater
//! (`NativeOps::from_process()`: armed only from a `.app` bundle and never
//! with `CLAUDIUS_UPDATER_DISABLED=1`).
//!
//! [`Shell::set_updater`] keeps it and runs `useElectronUpdater`'s mount
//! check: the app's first (and only) window gets it once, so the feed is
//! checked once per launch (the `UpdaterBanner` in `app/layout.tsx` mounts
//! once). Each frame the Settings page is handed the same updater for its
//! "Self-update" card. An apply that starts the swap quits through GPUI
//! (the updater's own `cx.quit()`), so the app's quit hooks run as on
//! Cmd-Q. The banner and the update modal are U30's.

use claudius_updater::Updater;
use gpui_kit::{Context, Entity};

use crate::shell::Shell;

/// The shell's updater, once main.rs gave it one.
#[derive(Default)]
pub(crate) struct UpdaterSlot {
    updater: Option<Entity<Updater>>,
}

impl Shell {
    /// Keeps the app's updater and runs its mount check (once per updater,
    /// however often this is called).
    pub fn set_updater(&mut self, updater: Entity<Updater>, cx: &mut Context<Self>) {
        updater.update(cx, |u, cx| u.mount(cx));
        self.updater = UpdaterSlot {
            updater: Some(updater),
        };
        sync(self, cx);
        cx.notify();
    }

    /// The app's updater, when the shell has one.
    pub fn updater(&self) -> Option<&Entity<Updater>> {
        self.updater.updater.as_ref()
    }
}

/// Hands the Settings page the updater (each frame; a no-op once it has it).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let (Some(updater), Some(screen)) = (shell.updater().cloned(), shell.settings.clone()) else {
        return;
    };
    screen.update(cx, |s, cx| s.set_updater(updater, cx));
}
