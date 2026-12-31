//! GF1121: a database that something else holds stops only what needs it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use claudius_core::db::{Mode, open_db};
use claudius_core::paths;

const HELD: Duration = Duration::from_millis(400);

/// Two workers and four queries waiting: the runtime's timers still fire,
/// and other work still runs, in each of the rounds.
#[test]
fn timers_and_other_work_go_on() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(paths::set_home_override(tmp.path().to_owned()));
    let cwd = "/held";
    let db = open_db(cwd, Mode::ReadWrite).unwrap();
    db.with(|c| c.execute_batch("CREATE TABLE t (n)")).unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let rows = Arc::new(AtomicU64::new(0));
    for round in 0..20u64 {
        let (held, is_held) = std::sync::mpsc::channel();
        // Another app, then another thread of this one.
        let holder = std::thread::spawn(move || {
            let hold = || {
                held.send(()).unwrap();
                std::thread::sleep(HELD);
            };
            if round % 2 == 0 {
                let other = rusqlite::Connection::open(paths::db_path(cwd)).unwrap();
                other.execute_batch("BEGIN IMMEDIATE").unwrap();
                hold();
                other.execute_batch("ROLLBACK").unwrap();
            } else {
                let db = open_db(cwd, Mode::ReadWrite).unwrap();
                db.with(|_| {
                    hold();
                    Ok(())
                })
                .unwrap();
            }
        });
        is_held.recv().unwrap();
        let slowest = rt.block_on(async {
            // From here: with every worker waiting, the ticks don't even begin.
            let begun = Instant::now();
            let writes: Vec<_> = (0..4)
                .map(|_| {
                    let rows = rows.clone();
                    tokio::spawn(async move {
                        let db = open_db(cwd, Mode::ReadWrite).unwrap();
                        db.with(|c| c.execute("INSERT INTO t VALUES (1)", []))
                            .unwrap();
                        rows.fetch_add(1, Ordering::SeqCst);
                    })
                })
                .collect();
            let ticks = tokio::spawn(async move {
                let mut slowest = Duration::ZERO;
                let mut t = begun;
                for _ in 0..20 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    tokio::spawn(async {}).await.unwrap();
                    slowest = slowest.max(t.elapsed());
                    t = Instant::now();
                }
                slowest
            });
            let slowest = ticks.await.unwrap();
            for w in writes {
                w.await.unwrap();
            }
            slowest
        });
        holder.join().unwrap();
        assert!(slowest < HELD / 2, "round {round}: {slowest:?}");
    }
    assert_eq!(rows.load(Ordering::SeqCst), 80);
}
