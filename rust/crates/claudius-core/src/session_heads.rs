//! What a list of the chats takes from each transcript's first and last
//! 64 KiB, kept while the file stays as it is (GP38).
//!
//! The SDK opens every listed transcript on each call, and so did this. Here
//! a call asks `lstat` first, and opens only the files that changed since: a
//! write, a replaced file, a `touch` or a `utimes` changes the [`FileKey`]
//! (the ctime can't be set from user space). What lies beside the transcript
//! (a title, an archived mark) is read on every call, as are its folder and
//! the chats it continues in. Nothing is kept off unix, where there is no
//! such key.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};

use crate::sessions_list::{continued_in, has_message_line, is_programmatic, recorded_cwd};
use crate::sessions_store::{HeadTail, InfoParts, read_head_tail, read_head_tail_keyed};
use crate::transcript_cache::FileKey;
use crate::{sessions_archived, sessions_list};

/// The bound of what is kept, about 1 KB a transcript.
const BUDGET: usize = 16 << 20;

/// What a listing reads in a transcript's head and tail.
pub(crate) struct HeadFacts {
    pub(crate) size: u64,
    pub(crate) continued_in: Option<String>,
    pub(crate) recorded_cwd: Option<String>,
    pub(crate) info: InfoParts,
    /// [`Self::programmatic`], once asked.
    programmatic: OnceLock<bool>,
    /// [`Self::has_message`], once asked.
    message: OnceLock<bool>,
    /// [`sessions_archived::last_prompt`], once asked.
    last_prompt: OnceLock<Option<i64>>,
}

impl HeadFacts {
    fn of(ht: &HeadTail) -> HeadFacts {
        HeadFacts {
            size: ht.size,
            continued_in: continued_in(&ht.tail),
            recorded_cwd: recorded_cwd(ht),
            info: InfoParts::of(ht),
            programmatic: OnceLock::new(),
            message: OnceLock::new(),
            last_prompt: OnceLock::new(),
        }
    }

    /// Whether `path`, which these are of, is a program's chat; `None` when it
    /// can't be read now. No list leaves those out by default, so it's looked
    /// up when one does.
    pub(crate) fn programmatic(&self, path: &Path) -> Option<bool> {
        once(&self.programmatic, || {
            let ht = read_head_tail(path)?;
            Some(is_programmatic(&ht.head, &ht.tail))
        })
    }

    /// Whether `path`, which these are of, has a message line. Only asked of
    /// a chat that another one continues in, so it's looked up then.
    pub(crate) fn has_message(&self, path: &Path) -> bool {
        once(&self.message, || {
            if has_message_line(&read_head_tail(path)?) {
                return Some(true);
            }
            if self.size <= 65_536 {
                return Some(false);
            }
            sessions_list::scan_for_parent_uuid(path).ok()
        })
        .unwrap_or(false)
    }

    /// When the user last sent something, as far as `path`'s head and tail
    /// say. Only an archived chat's is asked for, so it's looked up then.
    pub(crate) fn last_prompt(&self, path: &Path) -> Option<i64> {
        once(&self.last_prompt, || {
            Some(sessions_archived::last_prompt(&read_head_tail(path)?))
        })
        .flatten()
    }

    fn bytes(&self) -> usize {
        let len = |s: &Option<String>| s.as_ref().map_or(0, String::len);
        std::mem::size_of::<Self>()
            + len(&self.continued_in)
            + len(&self.recorded_cwd)
            + self.info.bytes()
    }
}

/// What `kept` has, or `read` gives. A read that failed isn't kept: the next
/// call tries again.
fn once<T: Copy>(kept: &OnceLock<T>, read: impl FnOnce() -> Option<T>) -> Option<T> {
    if let Some(known) = kept.get() {
        return Some(*known);
    }
    let now = read()?;
    Some(*kept.get_or_init(|| now))
}

type Files = HashMap<PathBuf, (FileKey, Arc<HeadFacts>)>;

/// The files used lately, and those used before them, which go when the
/// first are half the budget.
#[derive(Default)]
struct Kept {
    new: Files,
    old: Files,
    new_bytes: usize,
}

impl Kept {
    fn get(&mut self, path: &Path, key: FileKey) -> Option<Arc<HeadFacts>> {
        if let Some((k, facts)) = self.new.get(path) {
            return (*k == key).then(|| facts.clone());
        }
        let (k, facts) = self.old.remove(path)?;
        if k != key {
            return None;
        }
        self.put(path, key, facts.clone());
        Some(facts)
    }

    fn put(&mut self, path: &Path, key: FileKey, facts: Arc<HeadFacts>) {
        self.new_bytes += facts.bytes() + path.as_os_str().len();
        self.new.insert(path.to_owned(), (key, facts));
        if self.new_bytes > BUDGET / 2 {
            self.old = std::mem::take(&mut self.new);
            self.new_bytes = 0;
        }
    }
}

fn kept() -> MutexGuard<'static, Kept> {
    static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the head and tail of the transcript at `path` say; `None` when it
/// can't be read, is empty, or isn't a regular file (a link included).
pub(crate) fn facts(path: &Path) -> Option<Arc<HeadFacts>> {
    let key = if cfg!(unix) {
        FileKey::of(&std::fs::symlink_metadata(path).ok()?)
    } else {
        None
    };
    if let Some(key) = key
        && let Some(facts) = kept().get(path, key)
    {
        return Some(facts);
    }
    let (ht, key) = read_head_tail_keyed(path)?;
    let facts = Arc::new(HeadFacts::of(&ht));
    if let Some(key) = key.filter(|_| cfg!(unix)) {
        kept().put(path, key, facts.clone());
    }
    Some(facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_that_failed_is_tried_again() {
        let kept = OnceLock::new();
        assert_eq!(once(&kept, || None::<bool>), None);
        assert_eq!(once(&kept, || Some(true)), Some(true));
        assert_eq!(once(&kept, || Some(false)), Some(true));
    }
}
