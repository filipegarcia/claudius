//! How often and how much of a transcript is read, for the tests that keep a
//! live chat from reading its whole file again (GF879). Only files a test
//! [`watch`]es are counted, and only in debug builds.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// The reads of one file since [`take`] was last called for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reads {
    /// Reads that start at the beginning and go on to the end.
    pub whole: u64,
    pub bytes: u64,
    /// Messages built from their lines.
    pub built: u64,
    /// Reads of its first and last 64 KiB, as a list of the chats does.
    pub heads: u64,
}

#[cfg(debug_assertions)]
mod watched {
    use super::Reads;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, PoisonError};

    #[derive(Default)]
    struct Watched {
        reads: Reads,
        held: bool,
    }
    static ANY: AtomicBool = AtomicBool::new(false);
    static FILES: LazyLock<Mutex<HashMap<PathBuf, Watched>>> = LazyLock::new(Mutex::default);
    static FREED: Condvar = Condvar::new();

    fn files() -> MutexGuard<'static, HashMap<PathBuf, Watched>> {
        FILES.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn watch(path: &Path) {
        files().entry(path.to_owned()).or_default();
        ANY.store(true, Ordering::SeqCst);
    }
    pub fn hold(path: &Path, held: bool) {
        watch(path);
        files().entry(path.to_owned()).or_default().held = held;
        FREED.notify_all();
    }
    pub fn note(path: &Path, add: impl FnOnce(&mut Reads)) {
        if !ANY.load(Ordering::SeqCst) {
            return;
        }
        let mut all = files();
        while all.get(path).is_some_and(|w| w.held) {
            all = FREED.wait(all).unwrap_or_else(PoisonError::into_inner);
        }
        if let Some(w) = all.get_mut(path) {
            add(&mut w.reads);
        }
    }
    pub fn take(path: &Path) -> Reads {
        let mut all = files();
        all.get_mut(path)
            .map(|w| std::mem::take(&mut w.reads))
            .unwrap_or_default()
    }
}

/// Count the reads of `path` from here on.
#[doc(hidden)]
#[cfg(debug_assertions)]
pub fn watch(path: &Path) {
    watched::watch(path);
}

/// The reads of a watched `path`, counted from zero again afterwards.
#[doc(hidden)]
#[cfg(debug_assertions)]
pub fn take(path: &Path) -> Reads {
    watched::take(path)
}

/// Reads of `path` wait while this is held.
#[doc(hidden)]
#[cfg(debug_assertions)]
pub struct Held(std::path::PathBuf);

#[doc(hidden)]
#[cfg(debug_assertions)]
pub fn hold(path: &Path) -> Held {
    watched::hold(path, true);
    Held(path.to_owned())
}

#[cfg(debug_assertions)]
impl Drop for Held {
    fn drop(&mut self) {
        watched::hold(&self.0, false);
    }
}

pub(crate) fn note(path: &Path, add: impl FnOnce(&mut Reads)) {
    #[cfg(debug_assertions)]
    watched::note(path, add);
    #[cfg(not(debug_assertions))]
    let _ = (path, add);
}

/// A whole read of `bytes` bytes.
pub(crate) fn whole(path: &Path, bytes: usize) {
    note(path, |r| {
        r.whole += 1;
        r.bytes += bytes as u64;
    });
}

/// `path`, to be read from its start to its end, counted.
pub(crate) fn open(path: &Path) -> io::Result<Metered> {
    let file = File::open(path)?;
    whole(path, 0);
    Ok(Metered {
        file,
        #[cfg(debug_assertions)]
        path: path.to_owned(),
    })
}

pub(crate) struct Metered {
    file: File,
    #[cfg(debug_assertions)]
    path: std::path::PathBuf,
}

impl Read for Metered {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        #[cfg(debug_assertions)]
        note(&self.path, |r| r.bytes += n as u64);
        Ok(n)
    }
}
