//! What a page asked for and couldn't be given, because the database failed
//! (GF895).
//!
//! The web page takes a failed read of its saved tabs or its draft for "none
//! saved", and its next save would put that over the real ones. So a failed
//! read is remembered here, and what is saved after it is refused until a
//! read works, unless it loses nothing. In memory only: a page doesn't
//! outlive the read that failed for long, and a restart reads again.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

/// Why a save is refused.
pub const REFUSED: &str =
    "what is saved here couldn't be read, so it isn't replaced; reload to see it";

type Key = (String, String);

fn all() -> MutexGuard<'static, HashSet<Key>> {
    static UNREAD: LazyLock<Mutex<HashSet<Key>>> = LazyLock::new(Mutex::default);
    UNREAD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Notes how the read of `what` in `cwd`'s database went.
pub fn note(cwd: &str, what: &str, read_ok: bool) {
    let key = (cwd.to_owned(), what.to_owned());
    if read_ok {
        all().remove(&key);
    } else {
        all().insert(key);
    }
}

/// Whether a save of `what` may go ahead: always, unless its last read
/// failed; then only if `loses_nothing` says so of what is there now (an
/// error is a no).
pub fn may_save(
    cwd: &str,
    what: &str,
    loses_nothing: impl FnOnce() -> anyhow::Result<bool>,
) -> bool {
    let key = (cwd.to_owned(), what.to_owned());
    if !all().contains(&key) {
        return true;
    }
    let ok = loses_nothing().unwrap_or(false);
    if ok {
        all().remove(&key);
    }
    ok
}
