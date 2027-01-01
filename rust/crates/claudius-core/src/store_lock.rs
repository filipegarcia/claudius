//! Keeps another Claudius process out of a JSON file while this one reads,
//! changes and writes it (GF426). Not TS: each of its stores, and each of
//! ours, has a lock that works inside one process only, so two processes that
//! save at the same moment both write what they read before, and one of the
//! changes is gone.
//!
//! [`store`] holds an advisory `flock` on a folder, as the limits store does:
//! it leaves no file behind, and it ends with the process. Every Rust process
//! takes it; the TS doesn't, so against the TS only [`merge`] helps: what the
//! file holds right before it is replaced is compared with what was read, and
//! a change made in between is kept.
//!
//! Best effort. A save never fails for the lock: where the disk has none, or
//! when it isn't free within [`WAIT`], the save goes on as before.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

/// A save takes milliseconds; a process that holds the lock for longer hangs.
const WAIT: Duration = Duration::from_secs(5);

thread_local! {
    /// The folders this thread holds, by how many [`FolderLock`]s. A second
    /// `flock` of the same folder would wait for the first.
    static HELD: RefCell<HashMap<PathBuf, Held>> = RefCell::default();
}

struct Held {
    times: usize,
    /// For a [`store`]'s folder that wasn't there: the nearest one above it
    /// that was.
    made_in: Option<PathBuf>,
    _file: Option<std::fs::File>,
}

/// Lets go when dropped. It stays on its thread.
pub struct FolderLock {
    dir: PathBuf,
    _thread: std::marker::PhantomData<*const ()>,
}

impl Drop for FolderLock {
    fn drop(&mut self) {
        HELD.with_borrow_mut(|held| {
            if let Some(h) = held.get_mut(&self.dir) {
                h.times -= 1;
                if h.times == 0 {
                    // Nothing was saved: no folder stays behind. One with
                    // something in it isn't removed.
                    if let Some(above) = &h.made_in {
                        for dir in self.dir.ancestors().take_while(|d| d != above) {
                            if std::fs::remove_dir(dir).is_err() {
                                break;
                            }
                        }
                    }
                    // Closing the folder lets go of it.
                    held.remove(&self.dir);
                    READ.with_borrow_mut(|r| {
                        r.retain(|file, _| file.parent() != Some(self.dir.as_path()));
                    });
                }
            }
        });
    }
}

/// Holds a store's own folder, which is made first: held by a folder above it,
/// it would be free for the process that comes once it is there.
pub fn store(dir: &Path) -> FolderLock {
    hold(dir, true)
}

/// Holds `dir`. One that isn't there yet is held by the nearest folder above
/// it that is, and by itself from the next save on: a [`store`] makes its own.
pub fn folder(dir: &Path) -> FolderLock {
    hold(dir, false)
}

fn hold(dir: &Path, make: bool) -> FolderLock {
    let lock = FolderLock {
        dir: dir.to_owned(),
        _thread: std::marker::PhantomData,
    };
    let again = HELD.with_borrow_mut(|held| match held.get_mut(dir) {
        Some(h) => {
            h.times += 1;
            true
        }
        None => false,
    });
    if !again {
        let mut made_in = None;
        let file = take(dir, make.then_some(&mut made_in));
        let held = Held {
            times: 1,
            made_in,
            _file: file,
        };
        HELD.with_borrow_mut(|all| all.insert(dir.to_owned(), held));
    }
    lock
}

/// The folder that stands for a settings file or a `.mcp.json`: the project's
/// own one, which is there before its `.claude` is.
pub fn of_settings_file(file: &Path) -> FolderLock {
    let dir = file.parent().unwrap_or(Path::new("/"));
    match dir.parent() {
        Some(project) if dir.file_name().is_some_and(|n| n == ".claude") => folder(project),
        _ => folder(dir),
    }
}

/// Makes `dir`; `made_in` gets the nearest folder above it that was there.
fn make(dir: &Path, made_in: &mut Option<PathBuf>) {
    if !dir.exists() {
        *made_in = dir.ancestors().find(|d| d.exists()).map(Path::to_owned);
        // A save that can't make it says so itself.
        let _ = std::fs::create_dir_all(dir);
    }
}

#[cfg(unix)]
fn take(dir: &Path, mut made_in: Option<&mut Option<PathBuf>>) -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    let since = Instant::now();
    loop {
        if let Some(made_in) = &mut made_in {
            make(dir, made_in);
        }
        let at = dir.ancestors().find(|d| d.is_dir())?;
        let file = std::fs::File::open(at).ok()?;
        // SAFETY: a call on a descriptor that is open for all of it.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            // Its last holder may have removed it meanwhile (an unused one).
            let id = |m: std::fs::Metadata| (m.dev(), m.ino());
            let held = file.metadata().map(id).ok();
            if held.is_some() && held == std::fs::metadata(at).map(id).ok() {
                return Some(file);
            }
        } else {
            let e = std::io::Error::last_os_error();
            let held = e.kind() == std::io::ErrorKind::WouldBlock;
            if !held && e.kind() != std::io::ErrorKind::Interrupted {
                return None;
            }
        }
        if since.elapsed() > WAIT {
            tracing::warn!(
                "{} stays locked by another process; saving anyway",
                at.display()
            );
            return None;
        }
        crate::blocking::wait(|| std::thread::sleep(Duration::from_millis(3)));
    }
}

#[cfg(not(unix))]
fn take(dir: &Path, made_in: Option<&mut Option<PathBuf>>) -> Option<std::fs::File> {
    if let Some(made_in) = made_in {
        make(dir, made_in);
    }
    None
}

thread_local! {
    /// What this thread read of a file in a folder it holds.
    static READ: RefCell<HashMap<PathBuf, Value>> = RefCell::default();
}

/// What `file` held when its store read it (its empty store when there was no
/// file), for [`settle`]. Only a thread that holds the folder will write.
pub fn note_read(file: &Path, held: &Value) {
    let dir = file.parent().unwrap_or(Path::new("/"));
    if HELD.with_borrow(|h| h.contains_key(dir)) {
        READ.with_borrow_mut(|r| r.insert(file.to_owned(), held.clone()));
    }
}

/// What to write to `file` instead of `ours`: see [`merge`].
pub fn settle(file: &Path, ours: Value) -> Value {
    let Some(base) = READ.with_borrow_mut(|r| r.remove(file)) else {
        return ours;
    };
    let now = std::fs::read(file)
        .ok()
        .and_then(|b| crate::js_string::parse(&String::from_utf8_lossy(&b)).ok());
    match now {
        Some(theirs) => merge(&base, ours, &theirs),
        None => ours,
    }
}

/// What to write over `theirs`, the file as it is now, when this process read
/// `base` and made `ours` of it: `ours`, with what changed between `base` and
/// `theirs`. Lists of objects with an `id` are merged by it, and the entries
/// and the file itself key by key; a key both changed is ours.
pub fn merge(base: &Value, ours: Value, theirs: &Value) -> Value {
    if base == theirs {
        return ours;
    }
    match (base, ours, theirs) {
        (Value::Object(base), Value::Object(ours), Value::Object(theirs)) => {
            Value::Object(merge_keys(base, ours, theirs))
        }
        (Value::Array(base), Value::Array(ours), Value::Array(theirs))
            if [base, &ours, theirs]
                .iter()
                .all(|l| l.iter().all(|v| id(v).is_some())) =>
        {
            Value::Array(merge_entries(base, ours, theirs))
        }
        (base, ours, theirs) if *base == ours => theirs.clone(),
        (_, ours, _) => ours,
    }
}

fn id(v: &Value) -> Option<&str> {
    v.get("id")?.as_str()
}

fn merge_keys(
    base: &Map<String, Value>,
    mut ours: Map<String, Value>,
    theirs: &Map<String, Value>,
) -> Map<String, Value> {
    for (key, was) in base {
        if !theirs.contains_key(key) && ours.get(key) == Some(was) {
            ours.shift_remove(key);
        }
    }
    for (key, now) in theirs {
        let was = base.get(key);
        match (ours.get_mut(key), was) {
            (Some(mine), Some(was)) => *mine = merge(was, mine.take(), now),
            // We took it out, and they left it alone.
            (None, Some(was)) if was == now => {}
            (None, Some(_)) | (Some(_), None) => {}
            (None, None) => {
                ours.insert(key.clone(), now.clone());
            }
        }
    }
    ours
}

fn merge_entries(base: &[Value], ours: Vec<Value>, theirs: &[Value]) -> Vec<Value> {
    fn find<'a>(list: &'a [Value], of: &Value) -> Option<&'a Value> {
        list.iter().find(|v| id(v) == id(of))
    }
    let added = theirs
        .iter()
        .filter(|t| find(base, t).is_none() && find(&ours, t).is_none())
        .cloned()
        .collect::<Vec<_>>();
    let mut out: Vec<Value> = ours
        .into_iter()
        .filter_map(|mine| match (find(base, &mine), find(theirs, &mine)) {
            (Some(was), Some(now)) => Some(merge(was, mine, now)),
            // They took it out; it comes back only if we changed it.
            (Some(was), None) if *was == mine => None,
            _ => Some(mine),
        })
        .collect();
    out.extend(added);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_another_process_changed_in_between_is_kept() {
        let base = json!({"version": 1, "active": "a", "list": [
            {"id": "a", "name": "A", "at": 1}, {"id": "b", "name": "B"}, {"id": "c"}]});
        let ours = json!({"version": 1, "active": "b", "list": [
            {"id": "b", "name": "B"}, {"id": "a", "name": "A2", "at": 1}, {"id": "c"}, {"id": "d"}]});
        let theirs = json!({"version": 1, "active": "a", "new": 1, "list": [
            {"id": "a", "name": "A", "at": 2}, {"id": "b", "name": "B"}, {"id": "e"}]});
        assert_eq!(
            merge(&base, ours.clone(), &theirs),
            json!({"version": 1, "active": "b", "new": 1, "list": [
                {"id": "b", "name": "B"}, {"id": "a", "name": "A2", "at": 2}, {"id": "d"}, {"id": "e"}]})
        );
        assert_eq!(merge(&base, ours.clone(), &base), ours);
        // Nothing of ours, and a list without ids is taken whole.
        assert_eq!(merge(&base, base.clone(), &theirs), theirs);
        assert_eq!(
            merge(&json!([1]), json!([1, 2]), &json!([3])),
            json!([1, 2])
        );
    }

    #[test]
    fn one_thread_may_hold_a_folder_twice() {
        let dir = tempfile::tempdir().unwrap();
        let since = Instant::now();
        let one = folder(dir.path());
        let two = folder(dir.path());
        drop(one);
        let _three = of_settings_file(&dir.path().join(".claude/settings.json"));
        drop(two);
        assert!(since.elapsed() < WAIT);
    }
}
