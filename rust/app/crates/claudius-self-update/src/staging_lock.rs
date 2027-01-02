//! Who uses the staging directory (GF259, not in the TS): an app that stages
//! an update holds a shared `flock` on the directory until it exits, and
//! [`crate::markers::clear_staged_bundles`] removes nothing while another app
//! holds one. The lock goes with its process, so a crash leaves none.

#[cfg(unix)]
mod held {
    use std::collections::HashMap;
    use std::fs::File;
    use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

    use rustix::fs::{FlockOperation, flock};
    use rustix::io::Errno;

    /// This process's locks, by resolved directory.
    static HELD: LazyLock<Mutex<HashMap<String, File>>> = LazyLock::new(Mutex::default);

    fn held() -> MutexGuard<'static, HashMap<String, File>> {
        HELD.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn hold(root: &str) {
        let Ok(dir) = File::open(root) else { return };
        // Another app's clearing ends first.
        while let Err(Errno::INTR) = flock(&dir, FlockOperation::LockShared) {}
        held().insert(root.to_owned(), dir);
    }

    pub fn alone<T>(root: &str, f: impl FnOnce() -> T) -> Option<T> {
        let held = held();
        let opened;
        let (dir, ours) = match held.get(root) {
            Some(dir) => (dir, true),
            None => {
                let Ok(dir) = File::open(root) else {
                    return Some(f());
                };
                opened = dir;
                (&opened, false)
            }
        };
        // A file system without locks clears as before.
        let others = flock(dir, FlockOperation::NonBlockingLockExclusive) == Err(Errno::WOULDBLOCK);
        let result = (!others).then(f);
        if ours {
            // Back to the shared one: a failed upgrade may have dropped it.
            while let Err(Errno::INTR) = flock(dir, FlockOperation::LockShared) {}
        }
        result
    }
}

/// Holds `root` (resolved, existing) for this process, until it exits. Waits
/// for another app's clearing.
pub(crate) fn hold(root: &str) {
    #[cfg(unix)]
    held::hold(root);
    #[cfg(not(unix))]
    let _ = root;
}

/// Runs `f` with no other app holding `root`; `None`, without running it,
/// when one does.
pub(crate) fn alone<T>(root: &str, f: impl FnOnce() -> T) -> Option<T> {
    #[cfg(unix)]
    return held::alone(root, f);
    #[cfg(not(unix))]
    {
        let _ = root;
        Some(f())
    }
}
