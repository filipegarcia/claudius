//! Ending everything this process runs, within one time limit.
//!
//! Electron kills a server that still runs 8 s after it was told to stop. The
//! steps used to run one after another, each with a limit of its own, and
//! could take longer together (GF943, GF1116). Now chats, scheduled runs,
//! previews and helper runs end side by side, and what is left when the time
//! is up gets SIGKILL.
//!
//! ```text
//! 0          SIGTERM or stdin closed
//! 0 .. 6     each CLI: SIGTERM, SIGKILL 5 s later
//! 6          SIGKILL to what is left; the locks are released
//!   .. 6.9   open requests, at most 3 s
//! 7.4        a plain thread: SIGKILL to our children, and out
//! 8          Electron's SIGKILL
//! ```
//!
//! Only processes this one started are ended, and of those not `git`, which
//! finishes on its own.

use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use claudius_core::session_manager::SessionManager;
use claudius_core::{preview_server, process_group, scheduler, session_locks};
use futures::FutureExt;

/// For everything [`stop`] ends. A CLI killed at the end of [`CLI`] leaves
/// time to record its scheduled run.
pub const ENGINE: Duration = Duration::from_secs(6);
/// From a CLI's SIGTERM to its SIGKILL: what a `SessionEnd` hook gets
/// (GF739). The TS never kills one, but Electron ends the server.
const CLI: Duration = Duration::from_secs(5);
/// For open requests, but not past [`HTTP_END`].
const HTTP: Duration = Duration::from_secs(3);
const HTTP_END: Duration = Duration::from_millis(6900);
/// When the process ends whatever is still going on.
pub const HARD: Duration = Duration::from_millis(7400);

/// One part's panic doesn't keep the others from running.
async fn caught(part: impl Future<Output = ()>) {
    let _ = AssertUnwindSafe(part).catch_unwind().await;
}

/// Ends all chats, scheduled runs, previews and helper runs, in at most
/// `limit`. None can start afterwards.
pub async fn stop(mgr: &Arc<SessionManager>, scheduler: bool, limit: Duration) {
    claudius_agent::begin_exit_within(CLI);
    caught(async {
        mgr.refuse_starts();
        preview_server::refuse_starts();
    })
    .await;
    let all = async {
        tokio::join!(
            // First: it marks every chat ended before it waits, and one whose
            // CLI went before that would start another.
            caught(mgr.close_all()),
            caught(async {
                if scheduler {
                    scheduler::scheduler().stop().await;
                }
            }),
            caught(preview_server::shutdown()),
            caught(async {
                claudius_agent::end_rest();
                claudius_agent::all_gone().await;
            }),
        );
        caught(process_group::finish()).await;
    };
    if tokio::time::timeout(limit, all).await.is_err() {
        tracing::warn!("not everything stopped within {limit:?}; ending what is left");
    }
    kill_left();
    // Only once no CLI of ours can write any more.
    caught(async {
        if scheduler {
            scheduler::scheduler().release_lock();
        }
    })
    .await;
    caught(async { session_locks::release_all() }).await;
}

/// How long the open requests get, `asked` after the stop began.
pub fn http_time(asked: Duration) -> Duration {
    HTTP.min(HTTP_END.saturating_sub(asked))
}

/// SIGKILL to every CLI, `!` command and preview of ours still running. It
/// needs no runtime and doesn't wait.
pub fn kill_left() {
    claudius_agent::kill_left();
    process_group::kill_left();
    preview_server::kill_left();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limits_fit_into_electrons_eight_seconds() {
        let secs = |s: f64| Duration::from_secs_f64(s);
        assert_eq!(http_time(secs(0.1)), HTTP);
        assert_eq!(http_time(ENGINE), secs(0.9));
        assert_eq!(http_time(secs(7.0)), Duration::ZERO);
        // The last log lines take 0.3 s at most.
        assert!(CLI < ENGINE && ENGINE < HTTP_END && HTTP_END < HARD);
        assert!(HARD + secs(0.3) < secs(8.0));
    }
}
