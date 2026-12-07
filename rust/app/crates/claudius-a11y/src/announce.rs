//! A screen-reader announcer: the React chat's live region
//! (`ChatSurface.tsx` ~1918-1934, 2318), for any view.
//!
//! ```tsx
//! const announce = useCallback((message: string) => {
//!   if (announceTimer.current) clearTimeout(announceTimer.current);
//!   setLiveAnnouncement("");
//!   announceTimer.current = setTimeout(() => {
//!     setLiveAnnouncement(message);
//!     announceTimer.current = setTimeout(() => setLiveAnnouncement(""), 5000);
//!   }, 100);
//! }, []);
//! // <div role="status" aria-live="polite" className="sr-only">{liveAnnouncement}</div>
//! ```
//!
//! [`Announcer`] is a view: hold its `Entity`, draw it as a child, call
//! [`Announcer::announce`]. It draws a 1 px clipped `Status` node (`sr-only`)
//! with a polite or assertive live setting and the message as its value
//! (macOS's AccessKit adapter announces a live node when its value changes:
//! `accesskit_macos` `event.rs` ~236, ~299). Each announcement clears the
//! value first, so the same message twice is read twice; sets it
//! [`SETTLE`] later; and clears it [`CLEAR_AFTER`] after that. A new
//! announcement cancels the pending steps of the last one (the TS's
//! `clearTimeout`). While the value is empty the node has none, so clearing
//! it announces nothing.

use std::time::Duration;

use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, accesskit::Live, div,
    prelude::FluentBuilder as _, px,
};

use crate::extra::A11yExtra;

/// From the clear to the message: the TS's `setTimeout(…, 100)`.
pub const SETTLE: Duration = Duration::from_millis(100);
/// From the message to the clear: the TS's `setTimeout(…, 5000)`.
pub const CLEAR_AFTER: Duration = Duration::from_millis(5000);

/// `aria-live`: read after what the screen reader is saying, or at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Politeness {
    #[default]
    Polite,
    Assertive,
}

impl Politeness {
    pub fn live(self) -> Live {
        match self {
            Politeness::Polite => Live::Polite,
            Politeness::Assertive => Live::Assertive,
        }
    }
}

/// See the [module docs](self).
pub struct Announcer {
    id: SharedString,
    politeness: Politeness,
    /// What the node's value is now; empty between announcements.
    message: SharedString,
    /// The pending set and clear; dropping it cancels them.
    pending: Option<Task<()>>,
}

impl Announcer {
    /// An announcer whose node has the element id `id` (the TS's
    /// `data-testid`, e.g. `chat-live-announcer`).
    pub fn new(id: impl Into<SharedString>, politeness: Politeness) -> Self {
        Announcer {
            id: id.into(),
            politeness,
            message: SharedString::default(),
            pending: None,
        }
    }

    /// The node's value now (empty: none).
    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn politeness(&self) -> Politeness {
        self.politeness
    }

    /// Reads `message` out: cleared now, set after [`SETTLE`], cleared again
    /// [`CLEAR_AFTER`] later.
    pub fn announce(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        let message = message.into();
        self.set(SharedString::default(), cx);
        self.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            if this.update(cx, |a, cx| a.set(message, cx)).is_err() {
                return;
            }
            cx.background_executor().timer(CLEAR_AFTER).await;
            this.update(cx, |a, cx| a.set(SharedString::default(), cx))
                .ok();
        }));
    }

    fn set(&mut self, message: SharedString, cx: &mut Context<Self>) {
        if self.message != message {
            self.message = message;
            cx.notify();
        }
    }
}

impl Render for Announcer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let message = self.message.clone();
        // `sr-only`: 1 px, clipped, out of the flow; nothing painted.
        A11yExtra::new(
            div()
                .id(self.id.clone())
                .role(Role::Status)
                .when(!message.is_empty(), |d| d.aria_value(message))
                .absolute()
                .w(px(1.))
                .h(px(1.))
                .overflow_hidden(),
        )
        .a11y_live(self.politeness.live())
    }
}
