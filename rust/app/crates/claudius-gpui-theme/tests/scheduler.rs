//! gpui's scheduler for tests (GF1126, `vendor/gpui-pre-scheduler-0.3.12`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use gpui::{BackgroundExecutor, ForegroundExecutor, TestDispatcher};

/// Work that other threads schedule while one waits with a timeout.
#[test]
fn threads_may_schedule_during_a_blocking_wait() {
    let (done, ended) = mpsc::channel();
    // On a thread of its own, so that one that never ends fails the test.
    std::thread::spawn(move || {
        let dispatcher = TestDispatcher::new(0);
        dispatcher.scheduler().allow_parking();
        let dispatcher = Arc::new(dispatcher);
        let executor = BackgroundExecutor::new(dispatcher.clone());
        let foreground = ForegroundExecutor::new(dispatcher);
        let stop = Arc::new(AtomicBool::new(false));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let (executor, stop) = (executor.clone(), stop.clone());
                std::thread::spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        executor.spawn(async {}).detach();
                        std::thread::yield_now();
                    }
                })
            })
            .collect();
        for _ in 0..5_000 {
            let wait = foreground.block_with_timeout(Duration::from_micros(1), async {
                futures::pending!();
            });
            assert!(wait.is_err());
        }
        stop.store(true, Ordering::SeqCst);
        for thread in threads {
            thread.join().unwrap();
        }
        done.send(()).unwrap();
    });
    ended
        .recv_timeout(Duration::from_secs(60))
        .expect("the waits end");
}
