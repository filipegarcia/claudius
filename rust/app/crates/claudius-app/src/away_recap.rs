//! "Where were we?" by itself (GF07): the port of
//! `lib/client/useAwayRecap.ts` and its call in `ChatSurface.tsx:452`. The
//! chat asks for a recap (origin `away`) when the window comes back after
//! five minutes hidden.
//!
//! [`AwayRecap`] is the hook's `visibilitychange` listener, with the clock
//! handed in; [`Shell::away_recap_visibility`] drives it from the window's
//! visibility (`document.visibilityState` here: `Shell::set_window_hidden`).
//!
//! - **The clock is the wall's**, as `Date.now()`: a monotonic one stops
//!   while a Mac sleeps, and a closed lid is time away too.
//! - **No dedupe and no settings gate here**, as in the hook: the server
//!   answers `rate_limited` or `disabled`, and the banner goes back to idle.
//! - **A resting chat (U23) asks nothing**: it has no session bound (the
//!   hook's `enabled: !!session.sessionId`), and the request must not wake
//!   it, so it goes through [`LiveChat::observe`].
//! - **The primary pane's chat only.** The TS mounts the hook in the split
//!   pane and the detached window too, but natively neither draws
//!   `SessionRecapBanner` yet: a recap there would be paid for and not seen.
//!
//! [`LiveChat::observe`]: crate::chat::LiveChat::observe

use std::sync::Arc;

use claudius_composer::target::SessionCall;
use gpui_kit::App;

use crate::shell::Shell;

/// `DEFAULT_THRESHOLD_MS`: how long the window is hidden, at least, before
/// its return asks for a recap.
pub const THRESHOLD_MS: f64 = 5. * 60_000.;

/// `Date.now()`, which a test sets.
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

/// `useAwayRecap`'s state for the mounted chat.
pub struct AwayRecap {
    clock: Clock,
    /// `hiddenAtRef`: when the window went hidden.
    hidden_at: Option<f64>,
}

impl Default for AwayRecap {
    fn default() -> Self {
        Self {
            clock: Arc::new(|| claudius_core::now_ms() as f64),
            hidden_at: None,
        }
    }
}

impl AwayRecap {
    pub fn with_clock(clock: Clock) -> Self {
        Self {
            clock,
            hidden_at: None,
        }
    }

    /// The hook's mount: a window already hidden counts from now.
    pub fn mount(&mut self, hidden: bool) {
        self.hidden_at = hidden.then(|| (self.clock)());
    }

    /// The window was hidden or shown; whether to ask for a recap. A return
    /// ends the span whatever it answers, and `has_draft` is asked only
    /// once the rest holds.
    pub fn visibility_changed(
        &mut self,
        hidden: bool,
        enabled: bool,
        has_draft: impl FnOnce() -> bool,
    ) -> bool {
        if hidden {
            self.hidden_at = Some((self.clock)());
            return false;
        }
        let Some(hidden_at) = self.hidden_at.take() else {
            return false;
        };
        enabled && (self.clock)() - hidden_at >= THRESHOLD_MS && !has_draft()
    }
}

impl Shell {
    /// The clock the time away is measured on (tests).
    pub fn set_away_recap_clock(&mut self, clock: Clock) {
        self.away_recap = AwayRecap::with_clock(clock);
    }

    /// The window was hidden or shown: the mounted chat's `useAwayRecap`.
    pub(crate) fn away_recap_visibility(&mut self, hidden: bool, cx: &App) {
        let Some(slot) = &self.chat else {
            return;
        };
        let chat = &slot.chat;
        let enabled = !chat.is_resting() && chat.session_id().is_some_and(|id| !id.is_empty());
        // `getHasDraft`: the box's text, whitespace aside (attached images
        // don't count).
        let composer = self.composer();
        let has_draft = || {
            composer
                .as_ref()
                .is_some_and(|c| !claudius_agent::js::trim(c.read(cx).model().value()).is_empty())
        };
        if self
            .away_recap
            .visibility_changed(hidden, enabled, has_draft)
        {
            chat.observe(|s, env| {
                SessionCall::RequestRecap {
                    origin: "away".into(),
                }
                .apply(s, env)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{AwayRecap, THRESHOLD_MS};

    const FIVE_MIN: u64 = THRESHOLD_MS as u64;

    /// A hook and its clock, in ms.
    fn hook() -> (AwayRecap, Arc<AtomicU64>) {
        let now = Arc::new(AtomicU64::new(1_774_000_000_000));
        let clock = now.clone();
        let recap = AwayRecap::with_clock(Arc::new(move || clock.load(Ordering::SeqCst) as f64));
        (recap, now)
    }

    fn no_draft() -> bool {
        false
    }

    /// Hidden for `ms`, then shown.
    fn away(
        r: &mut AwayRecap,
        now: &AtomicU64,
        ms: u64,
        enabled: bool,
        has_draft: impl FnOnce() -> bool,
    ) -> bool {
        assert!(!r.visibility_changed(true, enabled, || panic!("asked on hide")));
        now.fetch_add(ms, Ordering::SeqCst);
        r.visibility_changed(false, enabled, has_draft)
    }

    #[test]
    fn five_minutes_hidden_ask_and_less_does_not() {
        let (mut r, now) = hook();
        r.mount(false);
        let unasked = || panic!("the draft is read only when a recap is due");
        assert!(!away(&mut r, &now, FIVE_MIN - 1, true, unasked));
        assert!(away(&mut r, &now, FIVE_MIN, true, no_draft));
        // Short spans don't add up.
        assert!(!away(&mut r, &now, FIVE_MIN - 1, true, no_draft));
        assert!(!away(&mut r, &now, FIVE_MIN - 1, true, no_draft));
        // Every long one asks: the dedupe is the server's.
        assert!(away(&mut r, &now, FIVE_MIN, true, no_draft));
        assert!(away(&mut r, &now, FIVE_MIN, true, no_draft));
    }

    #[test]
    fn a_return_ends_the_span_even_when_it_asks_nothing() {
        let (mut r, now) = hook();
        r.mount(false);
        // Never hidden.
        now.fetch_add(FIVE_MIN, Ordering::SeqCst);
        assert!(!r.visibility_changed(false, true, no_draft));
        // No session bound, then a draft typed: the next return is no
        // return without a new span.
        assert!(!away(&mut r, &now, FIVE_MIN, false, no_draft));
        assert!(!r.visibility_changed(false, true, no_draft));
        assert!(!away(&mut r, &now, FIVE_MIN, true, || true));
        assert!(!r.visibility_changed(false, true, no_draft));
    }

    #[test]
    fn a_chat_mounted_in_a_hidden_window_counts_from_its_mount() {
        let (mut r, now) = hook();
        r.mount(true);
        now.fetch_add(FIVE_MIN, Ordering::SeqCst);
        assert!(r.visibility_changed(false, true, no_draft));
        // A mount forgets the span of the chat before it.
        assert!(!r.visibility_changed(true, true, no_draft));
        now.fetch_add(FIVE_MIN, Ordering::SeqCst);
        r.mount(true);
        now.fetch_add(FIVE_MIN - 1, Ordering::SeqCst);
        assert!(!r.visibility_changed(false, true, no_draft));
    }
}
