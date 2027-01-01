//! gpui's scheduler for tests (GF1126, `vendor/gpui-pre-scheduler-0.3.12`).

use std::sync::{Arc, mpsc};
use std::thread::{JoinHandle, spawn};
use std::time::Duration;

use gpui::{BackgroundExecutor, ForegroundExecutor, TestDispatcher};

/// Work that other threads schedule while one waits with a timeout.
#[test]
fn threads_may_schedule_during_a_blocking_wait() {
    let (done, ended) = mpsc::channel();
    // On a thread of its own, so that one that never ends fails the test.
    spawn(move || {
        let dispatcher = Arc::new(TestDispatcher::new(0));
        dispatcher.scheduler().set_timeout_ticks(0..=10);
        let background = BackgroundExecutor::new(dispatcher.clone());
        let foreground = ForegroundExecutor::new(dispatcher);
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let background = background.clone();
                spawn(move || {
                    for _ in 0..2_000 {
                        background.spawn(async {}).detach();
                    }
                })
            })
            .collect();
        while !threads.iter().all(JoinHandle::is_finished) {
            let wait = foreground
                .block_with_timeout(Duration::from_millis(1), std::future::pending::<()>());
            assert!(wait.is_err());
        }
        done.send(()).unwrap();
    });
    ended
        .recv_timeout(Duration::from_secs(60))
        .expect("the waits end");
}
