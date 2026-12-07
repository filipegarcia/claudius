//! macOS file-permission priming in the shell (U18f): `FilePermissionsGate`
//! (mounted once from `app/layout.tsx`) and the modal Settings → "File
//! permissions (macOS)" re-opens (`FilePermissionsSection`).
//!
//! [`Shell::set_file_permissions`] gives the shell the bridge
//! (`window.claudius.permission.*`: claudius-file-permissions' [`Priming`],
//! the real home and the app's data dir in the app) and runs the gate: on
//! macOS, a launch whose marker isn't done marks it seen and opens the
//! modal. "Open permissions setup" opens it again
//! ([`Shell::open_file_permissions`]). The modal is drawn over the whole
//! window and takes the focus while it's open; closing it gives the focus
//! back.

use std::sync::Arc;

use claudius_file_permissions::{FilePermissionsModal, ModalEvent, Priming};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, IntoElement as _, Subscription,
    Window,
};

use crate::shell::Shell;

/// The shell's priming: the bridge, and the modal while it's open.
#[derive(Default)]
pub(crate) struct FilePermissionsSlot {
    priming: Option<Arc<dyn Priming>>,
    modal: Option<(Entity<FilePermissionsModal>, Subscription)>,
    /// Open on the next frame (the gate and Settings ask without a window).
    due: bool,
    /// The focus to give back when the modal closes.
    restore: Option<FocusHandle>,
}

impl Shell {
    /// The bridge (main.rs: the real home and the app's data dir), and the
    /// first-launch gate over it, off the UI thread.
    pub fn set_file_permissions(&mut self, priming: Arc<dyn Priming>, cx: &mut Context<Self>) {
        self.file_permissions.priming = Some(priming.clone());
        let gate = cx.background_spawn(claudius_file_permissions::gate(priming));
        cx.spawn(async move |this, cx| {
            if gate.await {
                this.update(cx, |s, cx| s.open_file_permissions(cx)).ok();
            }
        })
        .detach();
    }

    /// Opens the modal at its intro (Settings' "Open permissions setup",
    /// the gate); a no-op while it's open.
    pub fn open_file_permissions(&mut self, cx: &mut Context<Self>) {
        if self.file_permissions.modal.is_none() {
            self.file_permissions.due = true;
            cx.notify();
        }
    }

    /// The modal, while it's open.
    pub fn file_permissions_modal(&self) -> Option<Entity<FilePermissionsModal>> {
        self.file_permissions.modal.as_ref().map(|(m, _)| m.clone())
    }

    fn close_file_permissions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_permissions.modal.take().is_none() {
            return;
        }
        let restore = self
            .file_permissions
            .restore
            .take()
            .unwrap_or_else(|| self.focus.clone());
        window.focus(&restore, cx);
        cx.notify();
    }
}

/// Opens the modal when it's due (and focuses it); the open modal follows
/// the shell's theme.
pub(crate) fn sync(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let theme = shell.theme;
    // Only asked while it's closed ([`Shell::open_file_permissions`]).
    if std::mem::take(&mut shell.file_permissions.due) {
        let priming = shell.file_permissions.priming.clone();
        let modal = cx.new(|cx| FilePermissionsModal::new(priming, theme, cx));
        let sub = cx.subscribe_in(
            &modal,
            window,
            |this: &mut Shell, _, e: &ModalEvent, window, cx| match e {
                ModalEvent::Close => this.close_file_permissions(window, cx),
            },
        );
        shell.file_permissions.restore = window.focused(cx);
        window.focus(&modal.read(cx).focus_handle(), cx);
        shell.file_permissions.modal = Some((modal, sub));
    }
    if let Some((m, _)) = &shell.file_permissions.modal {
        m.update(cx, |m, cx| m.set_theme(theme, cx));
    }
}

/// The open modal, over the whole window.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .file_permissions
        .modal
        .as_ref()
        .map(|(m, _)| m.clone().into_any_element())
}
