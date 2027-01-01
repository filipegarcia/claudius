//! The shell's questions ([`crate::shell::Confirm`]), first "Close all tabs"'
//! (U35a): `closeAllTabs`' `confirm(msg)`
//! (ChatSurface.tsx:908), on `claudius-dialog`'s in-window confirm with the
//! browser's keys: OK has focus on open, Escape is Cancel, Enter is OK, Tab /
//! Shift-Tab cycle Cancel and OK, Space presses the focused one, and focus
//! goes back where it was. The look is the shell's from before: a 380px card
//! over the whole window, drawn in place (not deferred), ids `confirm`,
//! `confirm-no`, `confirm-yes`.

use claudius_dialog::{Answer, Ids, Look, Spec};
use gpui_kit::{AnyElement, Context, Window};

use crate::shell::{Confirm, OnYes, Shell};

/// The shell's card width, px (the pages' is 420).
pub(crate) const WIDTH: u16 = 380;

/// The dialog's ids: the shell's from before (`confirm` on the backdrop,
/// `confirm-no` / `confirm-yes` on Cancel / OK).
pub(crate) fn ids() -> Ids {
    Ids {
        backdrop: "confirm".into(),
        card: "confirm-card".into(),
        message: "confirm-message".into(),
        input: "confirm-input".into(),
        cancel: "confirm-no".into(),
        ok: "confirm-yes".into(),
    }
}

/// The dialog for a pending question; About has only an OK.
pub(crate) fn spec(question: &Confirm) -> Spec {
    let message = question.message.clone();
    let spec = match question.yes {
        OnYes::About => Spec::alert(message, ids()),
        _ => Spec::confirm(message, ids()),
    };
    spec.look(Look {
        priority: None,
        width: WIDTH,
        ..Look::default()
    })
}

/// Opens or closes the dialog to match the shell's `confirm`, moving the focus
/// in or back. At the top of the shell's `render`.
pub(crate) fn sync(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let want = shell.confirm.as_ref().map(spec);
    claudius_dialog::sync(&mut shell.confirm_dialog, want, window, cx);
}

/// The open dialog over the window: OK / Enter is a yes, Cancel /
/// Escape a no ([`Shell::answer_confirm`]).
pub(crate) fn element(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let d = shell.confirm_dialog.as_ref()?;
    Some(
        d.render(shell.theme, cx, |shell, answer: Answer, window, cx| {
            shell.answer_confirm(answer.ok(), window, cx)
        }),
    )
}
