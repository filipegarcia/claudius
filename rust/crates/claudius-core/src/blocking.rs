//! Waiting on an async worker without stopping the runtime (GF1121).
//!
//! The database is synchronous, as better-sqlite3 is, and much of what uses
//! it runs on async workers. Another app can hold it for seconds, and a
//! worker that waits may be the one that polls the timers and the network:
//! then nothing in the server goes on, whatever the other workers do. So a
//! wait that turns out to be a real one hands the worker's duties to another
//! thread first. One that isn't (nearly all) costs nothing more.

use std::sync::{LockResult, Mutex, MutexGuard, TryLockError};

use tokio::runtime::{Handle, RuntimeFlavor};

/// Runs `f`, which waits. On a runtime of one thread there is nobody to hand
/// over to, and outside one nothing to hand over.
pub fn wait<T>(f: impl FnOnce() -> T) -> T {
    match Handle::try_current() {
        Ok(rt) if rt.runtime_flavor() == RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(f)
        }
        _ => f(),
    }
}

/// `m.lock()`, for a lock that may be held during a database call.
pub fn lock<T>(m: &Mutex<T>) -> LockResult<MutexGuard<'_, T>> {
    // Held for a moment only, as a rule.
    for _ in 0..20 {
        match m.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(e)) => return Err(e),
            Err(TryLockError::WouldBlock) => std::thread::yield_now(),
        }
    }
    wait(|| m.lock())
}
