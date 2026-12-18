//! The composer's accessibility helpers (U22g): the visually hidden live
//! region and focus-keeping helper. The controls' focus ring is
//! claudius-a11y's (`Ring`).
//!
//! - [`KeepsFocus`]: a mouse press on a control doesn't move the focus.
//! - [`sr_status`]: `<div role="status" aria-live="polite"
//!   className="sr-only">` (ChatSurface.tsx:2318):
//!   a 1 px clipped `Status` node whose value is the text, and no value
//!   while the text is empty (clearing it announces nothing).

use claudius_a11y::{A11yExt as _, A11yExtra, Live, Role};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Div, InteractiveElement, MouseButton, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, div, px,
};

/// The element id of the "Message queued." live region: the TS's
/// `data-testid` (ChatSurface.tsx:2318).
pub const QUEUE_LIVE_ID: &str = "chat-live-announcer";

/// A mouse press on a composer control leaves the focus where it is, as
/// every press on one did before the controls became focusable (U22g): the
/// editor keeps the keys after a click on the microphone, a queue row or
/// the paperclip, and the composer's focus rules (U07f) hold as written.
/// Only Tab focuses a control. Chromium would focus a clicked button.
pub(super) trait KeepsFocus: InteractiveElement + Sized {
    fn keeps_focus(self) -> Self {
        self.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }
}

impl<E: InteractiveElement> KeepsFocus for E {}

/// An `sr-only` polite status whose value is `text` (none while empty).
pub(super) fn sr_status(id: &'static str, text: &str) -> A11yExtra<Stateful<Div>> {
    let value: SharedString = text.to_owned().into();
    div()
        .id(id)
        .role(Role::Status)
        .when(!value.is_empty(), |d| d.aria_value(value))
        .absolute()
        .w(px(1.))
        .h(px(1.))
        .overflow_hidden()
        .a11y_live(Live::Polite)
}
