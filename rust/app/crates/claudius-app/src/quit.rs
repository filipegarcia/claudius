//! The app's quit (GF724): the boxes' last saves first, the engine after.
//!
//! GPUI calls every quit handler, then polls their futures for 200 ms. The
//! boxes start their saves in their handlers, so what waits for those saves
//! has to be in a future, and it blocks there: the tokio runtime does the
//! work meanwhile.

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

/// What the windows keep (`localStorage`) is on disk before the app is gone.
pub fn save_store(cx: &mut App) {
    cx.on_app_quit(|_| async {
        // In the future, not the handler: closing the windows changes it too.
        if !crate::store::flush(DRAFTS) {
            eprintln!("claudius-app: the window's settings weren't saved in time");
        }
    })
    .detach();
}

/// Runs `stop` (the engine's end) when the app quits, once the drafts are
/// saved. No message leaves its box after that.
pub fn on_quit(stop: impl Fn() + Clone + 'static, cx: &mut App) {
    cx.on_app_quit(move |cx| {
        let lanes: Vec<Lanes> = cx.default_global::<Windows>().0.clone();
        for l in &lanes {
            l.begin_quit();
        }
        let stop = stop.clone();
        async move {
            let saved = |l: &Lanes| {
                if !l.wait_saved(DRAFTS) {
                    eprintln!("claudius-app: a draft wasn't saved in time");
                }
            };
            lanes.iter().for_each(saved);
            stop();
            lanes.iter().for_each(saved);
        }
    })
    .detach();
}
