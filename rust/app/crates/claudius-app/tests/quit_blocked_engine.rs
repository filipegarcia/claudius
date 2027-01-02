//! GF946: the quit ends in time with every thread of the engine stuck (a
//! silent network folder). A test binary of its own, with one test: nothing
//! starts in this process afterwards.

// The fake CLI and its process control are Unix only.
#![cfg(unix)]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use claudius_app::data::ShellData;
use futures::executor::block_on;
use world::{wait_for, world};

#[test]
fn the_quit_ends_with_every_engine_thread_stuck() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let ws = w.workspaces[0].id.clone();
    block_on(w.data.create_session(&ws)).unwrap();

    let (stuck, free) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let rt = w.backend.handle();
    let threads = rt.metrics().num_workers();
    // Each holds its thread, so each thread gets one.
    for _ in 0..threads {
        let (stuck, free) = (stuck.clone(), free.clone());
        rt.spawn(async move {
            stuck.fetch_add(1, Ordering::SeqCst);
            while !free.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
    }
    wait_for("every thread stuck", Duration::from_secs(30), || {
        (stuck.load(Ordering::SeqCst) == threads).then_some(())
    });

    let (tx, rx) = mpsc::channel();
    let backend = w.backend.clone();
    std::thread::spawn(move || {
        backend.quit();
        let _ = tx.send(());
    });
    // The saves' 6 s, the commits' 1.5 s and the engine's 7 s.
    let ended = rx.recv_timeout(Duration::from_secs(20));
    // Before the runtime goes, which waits for its threads.
    free.store(true, Ordering::SeqCst);
    assert!(ended.is_ok(), "the quit waits for the stuck threads");
}
