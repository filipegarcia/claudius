//! Keeps macOS from slowing the app down while its window is covered,
//! minimized or hidden (App Nap, GF835). The engine runs in this process,
//! so turns, permission requests, notifications and scheduled jobs would
//! slow down with the window.
//!
//! The Mac and its display still sleep when idle: GPUI's guard is
//! `NSActivityUserInitiatedAllowingIdleSystemSleep` (gpui-pre-apple's
//! `dispatcher.rs`), which has neither the idle system sleep nor the idle
//! display sleep bit. Elsewhere than on macOS the guard does nothing.

use gpui_kit::{ActivityGuard, App, Global};

/// What the activity is for, as macOS's tools show it.
const REASON: &str = "Claudius runs chats and scheduled jobs";

/// The activity; it ends when this drops.
struct KeepRunning {
    _activity: ActivityGuard,
}

impl Global for KeepRunning {}

/// Holds the activity for as long as the app lives. Held throughout, not
/// only during a turn: a scheduled job has to start on time as well.
pub fn hold(cx: &mut App) {
    hold_with(cx, |cx| cx.background_executor().prevent_app_nap(REASON));
}

fn hold_with(cx: &mut App, begin: impl FnOnce(&App) -> ActivityGuard) {
    if !cx.has_global::<KeepRunning>() {
        let activity = begin(cx);
        cx.set_global(KeepRunning {
            _activity: activity,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gpui::{TestAppContext, TestDispatcher};

    use super::*;

    #[test]
    fn the_activity_begins_once_and_lasts() {
        let cx = TestAppContext::build(TestDispatcher::new(0), None);
        let (begun, ended) = (Cell::new(0), Arc::new(AtomicUsize::new(0)));
        for _ in 0..2 {
            cx.update(|cx| {
                hold_with(cx, |_| {
                    begun.set(begun.get() + 1);
                    let ended = ended.clone();
                    ActivityGuard::new(move || {
                        ended.fetch_add(1, Ordering::SeqCst);
                    })
                })
            });
            cx.run_until_parked();
        }
        assert_eq!((begun.get(), ended.load(Ordering::SeqCst)), (1, 0));
    }
}
