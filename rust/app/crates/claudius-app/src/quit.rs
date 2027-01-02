//! The app's quit (GF724, GF725, GF185): the windows go at once, then the
//! boxes' last saves, the running writes, and the engine last.
//!
//! GPUI calls every quit handler, closes the windows, then polls the
//! handlers' futures for 200 ms. The boxes start their saves in their
//! handlers, so what waits for those saves has to be in a future, and it
//! blocks there: the tokio runtime does the work meanwhile. AppKit ends the
//! process after that, so nothing may wait for a task of the window's
//! thread.

use std::time::Duration;

use claudius_transport::Lanes;
use gpui_kit::{App, Global};

/// How long the quit waits for the drafts, before and again after the
/// engine's end (which answers the messages it hadn't taken).
const DRAFTS: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Windows(Vec<Lanes>);

impl Global for Windows {}

/// The write lanes a quit waits for: each main window's.
pub(crate) fn watch(lanes: Lanes, cx: &mut App) {
    cx.default_global::<Windows>().0.push(lanes);
}

/// When the app quits: `hide` (the windows, [`hide_windows`]), the drafts
/// and what the windows keep, `stop` (the running writes and the engine's
/// end), the drafts of the messages the engine gave back. `held` is dropped
/// last: another start finds the app there until then. No message leaves its
/// box once the quit has begun.
pub fn on_quit(
    hide: impl FnOnce() + 'static,
    stop: impl FnOnce() + 'static,
    held: impl Sized + 'static,
    cx: &mut App,
) {
    let mut once = Some((hide, stop, held));
    cx.on_app_quit(move |cx| {
        let lanes: Vec<Lanes> = cx.default_global::<Windows>().0.clone();
        for l in &lanes {
            l.begin_quit();
        }
        crate::at_work::note(cx);
        let once = once.take();
        async move {
            let Some((hide, stop, held)) = once else {
                return;
            };
            // Not in the handler: a window that goes while the app is still
            // borrowed calls back into it.
            hide();
            let saved = |l: &Lanes| {
                if !l.wait_saved(DRAFTS) {
                    eprintln!("claudius-app: a draft wasn't saved in time");
                }
            };
            lanes.iter().for_each(saved);
            // `localStorage`. Closing the windows changes it too.
            if !crate::store::flush(DRAFTS) {
                eprintln!("claudius-app: the window's settings weren't saved in time");
            }
            stop();
            lanes.iter().for_each(saved);
            drop(held);
        }
    })
    .detach();
}

/// Takes every window off the screen now. GPUI only asks for it, on the
/// thread the quit then blocks.
pub fn hide_windows() {
    #[cfg(target_os = "macos")]
    {
        use objc2::runtime::AnyClass;
        let Some(mtm) = objc2::MainThreadMarker::new() else {
            return;
        };
        for w in &objc2_app_kit::NSApplication::sharedApplication(mtm).windows() {
            w.orderOut(None);
        }
        // What is drawn through layers waits for the run loop otherwise.
        if let Some(class) = AnyClass::get(c"CATransaction") {
            // SAFETY: `+[CATransaction flush]` takes and returns nothing.
            let () = unsafe { objc2::msg_send![class, flush] };
        }
    }
}
