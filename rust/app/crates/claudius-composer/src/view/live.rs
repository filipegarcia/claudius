//! The composer's accessibility helpers (U22g): the focus ring its controls
//! draw, the visually hidden live regions, and ModeSelector's announcement.
//!
//! - [`inset_ring`]: the keyboard focus ring. claudius-a11y's outer `Ring`
//!   is a drop shadow GPUI paints as a filled box under the element, so a
//!   control without an opaque background (the paperclip, the queue rows'
//!   buttons, the hints) would fill with the accent; an inset shadow is cut
//!   to the element (U22e's and U22d's `inset_ring`).
//! - [`KeepsFocus`]: a mouse press on a control doesn't move the focus.
//! - [`sr_status`]: `<div role="status" aria-live="polite"
//!   className="sr-only">` (ChatSurface.tsx:2318, ModeSelector.tsx:120-127):
//!   a 1 px clipped `Status` node whose value is the text, and no value
//!   while the text is empty (clearing it announces nothing).
//! - [`ModeLive`]: ModeSelector's `prevModeRef` and `announcement`
//!   (ModeSelector.tsx:91-97): nothing is said for the mode the selector
//!   mounts with, each later change says the new mode, and the text stays
//!   until the next change.

use claudius_a11y::{A11yExt as _, A11yExtra, Live, Role};
use claudius_gpui_theme::hsla;
use claudius_theme::Rgba;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    BoxShadow, Div, InteractiveElement, MouseButton, SharedString, Stateful,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, div, px,
};

/// The element id of the "Message queued." live region: the TS's
/// `data-testid` (ChatSurface.tsx:2318).
pub const QUEUE_LIVE_ID: &str = "chat-live-announcer";
/// The element id of the permission mode's live region: the TS's
/// `data-testid` (ModeSelector.tsx:121).
pub const MODE_LIVE_ID: &str = "mode-selector-announcement";

/// A 2 px ring along the inside edge of a focused control, in `c`.
pub(super) fn inset_ring(c: Rgba) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    let color = hsla(c);
    move |s| {
        s.shadow(vec![
            BoxShadow::new(px(0.), px(0.), color)
                .spread_radius(px(claudius_a11y::press::RING_WIDTH))
                .inset(),
        ])
    }
}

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

/// ModeSelector's announcement state: see the [module docs](self).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModeLive {
    /// `prevModeRef`: the mode last seen (`None`: not mounted).
    seen: Option<String>,
    /// `announcement`.
    said: String,
}

impl ModeLive {
    /// The selector's `mode` prop this render. `say` words a mode's
    /// announcement. `true` when the announcement changed.
    pub fn observe(&mut self, mode: &str, say: impl FnOnce(&str) -> String) -> bool {
        match &self.seen {
            // The first render seeds the ref: the mount is no change.
            None => {
                self.seen = Some(mode.to_owned());
                false
            }
            Some(prev) if prev == mode => false,
            Some(_) => {
                self.seen = Some(mode.to_owned());
                let next = say(mode);
                let changed = next != self.said;
                self.said = next;
                changed
            }
        }
    }

    /// The selector unmounted (zen, the page left): a new mount starts
    /// silent, seeded with the mode it mounts with. `true` when there was
    /// an announcement to drop.
    pub fn unmount(&mut self) -> bool {
        self.seen = None;
        !std::mem::take(&mut self.said).is_empty()
    }

    /// The live region's text (empty until the first change).
    pub fn said(&self) -> &str {
        &self.said
    }

    /// Whether the selector is mounted (a mode was seen).
    pub fn mounted(&self) -> bool {
        self.seen.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::ModeLive;

    fn say(mode: &str) -> String {
        format!("Permission mode: {mode}")
    }

    #[test]
    fn the_mount_is_silent_and_each_change_says_the_new_mode() {
        let mut live = ModeLive::default();
        assert!(!live.mounted());
        // The first render is not "a change" (ModeSelector.tsx:91-93).
        assert!(!live.observe("default", say));
        assert!(live.mounted());
        assert_eq!(live.said(), "");
        // The same mode again: nothing.
        assert!(!live.observe("default", say));
        assert_eq!(live.said(), "");
        assert!(live.observe("acceptEdits", say));
        assert_eq!(live.said(), "Permission mode: acceptEdits");
        // The text stays until the next change.
        assert!(!live.observe("acceptEdits", say));
        assert_eq!(live.said(), "Permission mode: acceptEdits");
        assert!(live.observe("plan", say));
        assert_eq!(live.said(), "Permission mode: plan");
        // Back to the first mode is a change too.
        assert!(live.observe("default", say));
        assert_eq!(live.said(), "Permission mode: default");
    }

    #[test]
    fn a_new_mount_starts_silent_with_the_mode_it_mounts_with() {
        let mut live = ModeLive::default();
        // Nothing to drop before a change.
        live.observe("default", say);
        assert!(!live.unmount());
        assert!(!live.mounted());
        live.observe("default", say);
        live.observe("plan", say);
        assert!(live.unmount());
        assert_eq!(live.said(), "");
        assert!(!live.mounted());
        // Mounting in `plan` says nothing; leaving it does.
        assert!(!live.observe("plan", say));
        assert_eq!(live.said(), "");
        assert!(live.observe("auto", say));
        assert_eq!(live.said(), "Permission mode: auto");
    }

    #[test]
    fn a_change_whose_words_are_the_same_reports_no_change() {
        let mut live = ModeLive::default();
        live.observe("a", |_| "same".into());
        assert!(live.observe("b", |_| "same".into()));
        assert!(!live.observe("c", |_| "same".into()));
        assert_eq!(live.said(), "same");
    }
}
