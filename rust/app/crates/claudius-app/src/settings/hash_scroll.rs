//! `/settings#self-update` (U30), where the native `/updater` redirect
//! lands, and `/settings#rate-limit-warning` (GF288), where the chat's and
//! the rail's "change threshold" go, and `/settings#mcp` (GF74), the MCP
//! page's links. Arriving with one of them, or the
//! `#fragment` turning to it on the shown page (a hash-only navigation: the
//! card's own "Open updater"), scrolls the page so that section is at its
//! top, as a browser's hash scroll (`scrollIntoView()`, `block: "start"`)
//! would, once it is laid out. A search that hides it drops the scroll; the
//! same fragment again scrolls nothing (a scroll is per navigation).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{Div, IntoElement, ParentElement as _, Pixels, Window, div, point, px};

use super::SettingsScreen;
use crate::route::{MCP_HASH, RATE_LIMIT_HASH, SELF_UPDATE_HASH};

/// A section a `#fragment` names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Anchor {
    SelfUpdate,
    RateLimit,
    Mcp,
}

/// What the page keeps for the hash scroll.
#[derive(Default)]
pub(super) struct HashScroll {
    /// The URL's `#fragment` while the page shows.
    hash: Option<String>,
    /// The section to scroll to.
    due: Option<Anchor>,
    /// Where it was last laid out: its top and the page's scroll offset
    /// then.
    at: Rc<Cell<Option<(Pixels, Pixels)>>>,
}

impl SettingsScreen {
    /// The URL's `#fragment` while the route shows the page (`None`
    /// otherwise), each frame.
    pub fn sync_hash(&mut self, hash: Option<&str>, cx: &mut gpui_kit::Context<Self>) {
        let a = &mut self.hash_scroll;
        if a.hash.as_deref() == hash {
            return;
        }
        a.hash = hash.map(str::to_owned);
        let due = match hash {
            Some(SELF_UPDATE_HASH) => Anchor::SelfUpdate,
            Some(RATE_LIMIT_HASH) => Anchor::RateLimit,
            Some(MCP_HASH) => Anchor::Mcp,
            _ => return,
        };
        a.due = Some(due);
        // Wait for this frame's layout, not an earlier visit's.
        a.at.set(None);
        cx.notify();
    }

    /// The section the next frames scroll to.
    pub(super) fn hash_due(&self) -> Option<Anchor> {
        self.hash_scroll.due
    }

    /// The hash scroll, when due: on the frame after the section is laid
    /// out (`shown`, whether the page draws it).
    pub(super) fn scroll_to_hash(&mut self, shown: bool, window: &mut Window) {
        let a = &mut self.hash_scroll;
        if a.due.is_none() {
            return;
        }
        if !shown {
            a.due = None;
            return;
        }
        let (Some((top, painted_offset)), Some(scroll)) = (a.at.get(), self.scroll.as_ref()) else {
            window.request_animation_frame();
            return;
        };
        a.due = None;
        let in_content = f32::from(top - painted_offset - scroll.bounds().top());
        let max = f32::from(scroll.max_offset().y).max(0.);
        let to = in_content.clamp(0., max);
        scroll.set_offset(point(scroll.offset().x, px(-to)));
    }

    /// The section `anchor` names, recording where it is laid out while it
    /// is the one to scroll to.
    pub(super) fn anchored(&self, anchor: Anchor, section: impl IntoElement) -> Div {
        let due = self.hash_scroll.due == Some(anchor);
        let at = self.hash_scroll.at.clone();
        let scroll = self.scroll.clone();
        div()
            .on_children_prepainted(move |cards, _, _| {
                if due && let (Some(card), Some(scroll)) = (cards.first(), scroll.as_ref()) {
                    at.set(Some((card.top(), scroll.offset().y)));
                }
            })
            .child(section)
    }
}
