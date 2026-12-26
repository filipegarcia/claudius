//! `/settings#self-update` (U30): where the native `/updater` redirect
//! lands. Arriving with that `#fragment`, or the fragment turning to it on
//! the shown page (a hash-only navigation: the card's own "Open updater"),
//! scrolls the page so the "Self-update" card is at its top, as a browser's
//! hash scroll (`scrollIntoView()`, `block: "start"`) would, once the card
//! is laid out. A search that hides the card drops the scroll; the same
//! fragment again scrolls nothing (a scroll is per navigation).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{Div, ParentElement as _, Pixels, Window, div, point, px};

use super::SettingsScreen;
use crate::route::SELF_UPDATE_HASH;

/// What the page keeps for the hash scroll.
#[derive(Default)]
pub(super) struct SelfUpdateAnchor {
    /// The URL's `#fragment` while the page shows.
    hash: Option<String>,
    /// The scroll to the card is due.
    due: bool,
    /// Where the card was last laid out: its top and the page's scroll
    /// offset then.
    at: Rc<Cell<Option<(Pixels, Pixels)>>>,
}

impl SettingsScreen {
    /// The URL's `#fragment` while the route shows the page (`None`
    /// otherwise), each frame.
    pub fn sync_hash(&mut self, hash: Option<&str>, cx: &mut gpui_kit::Context<Self>) {
        let a = &mut self.self_update_anchor;
        if a.hash.as_deref() == hash {
            return;
        }
        a.hash = hash.map(str::to_owned);
        if hash == Some(SELF_UPDATE_HASH) {
            a.due = true;
            // Wait for this frame's layout, not an earlier visit's.
            a.at.set(None);
            cx.notify();
        }
    }

    /// The hash scroll, when due: on the frame after the card is laid out.
    pub(super) fn self_update_scroll(&mut self, card_shown: bool, window: &mut Window) {
        let a = &mut self.self_update_anchor;
        if !a.due {
            return;
        }
        if !card_shown {
            a.due = false;
            return;
        }
        let (Some((top, painted_offset)), Some(scroll)) = (a.at.get(), self.scroll.as_ref()) else {
            window.request_animation_frame();
            return;
        };
        a.due = false;
        let in_content = f32::from(top - painted_offset - scroll.bounds().top());
        let max = f32::from(scroll.max_offset().y).max(0.);
        let to = in_content.clamp(0., max);
        scroll.set_offset(point(scroll.offset().x, px(-to)));
    }

    /// The "Self-update" section, recording where its card is laid out.
    pub(super) fn self_update_section(&self) -> Div {
        let at = self.self_update_anchor.at.clone();
        let scroll = self.scroll.clone();
        div()
            .on_children_prepainted(move |cards, _, _| {
                if let (Some(card), Some(scroll)) = (cards.first(), scroll.as_ref()) {
                    at.set(Some((card.top(), scroll.offset().y)));
                }
            })
            .child(self.updater_card.0.clone())
    }
}
