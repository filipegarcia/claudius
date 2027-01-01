//! The thread that writes the store's files (GP29): the main thread only
//! says what changed. Changes that come together are one write. Every store
//! over the same file ([`super::LocalStore`]'s copies in the pop-outs) writes
//! through here, in the order of the changes.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use serde_json::{Map, Value};

pub(super) type Items = IndexMap<String, String>;

/// How long a write waits for more changes, unless someone waits for it.
const TOGETHER: Duration = Duration::from_millis(50);

#[derive(Default)]
struct File {
    /// The changes no write has landed yet (`None`: removed).
    changes: IndexMap<String, Option<String>>,
    /// Some came since the last try: a failed one is tried again with the
    /// next change.
    due: bool,
    writing: bool,
    /// What the file held after the last try, for when it is gone or damaged:
    /// then it is written whole.
    held: Option<Map<String, Value>>,
    writes: u64,
}

impl File {
    fn busy(&self) -> bool {
        self.due || self.writing
    }
}

#[derive(Default)]
struct Files {
    files: IndexMap<PathBuf, File>,
    running: bool,
    /// Those waiting for their changes to be on disk.
    waiting: usize,
}

static FILES: LazyLock<(Mutex<Files>, Condvar)> = LazyLock::new(Default::default);

fn files() -> MutexGuard<'static, Files> {
    FILES.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// `key` changed in the file at `path`. `all` gives the store's items, asked
/// for only when nothing is known about the file yet.
pub(super) fn change(path: &Path, key: &str, value: Option<&str>, all: impl FnOnce() -> Items) {
    let mut files = files();
    if !files.files.contains_key(path) {
        files.files.insert(path.to_owned(), File::default());
    }
    let file = &mut files.files[path];
    file.held.get_or_insert_with(|| {
        all()
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect()
    });
    file.changes
        .insert(key.to_owned(), value.map(str::to_owned));
    file.due = true;
    if !files.running {
        files.running = std::thread::Builder::new()
            .name("claudius-local-storage".into())
            .spawn(run)
            .is_ok();
        if !files.running {
            drop(files);
            while write_one() {}
            return;
        }
    }
    FILES.1.notify_all();
}

/// Waits until what changed so far was written (or failed to be), up to
/// `limit`; `path`: in that file only. Whether it was in time.
pub(super) fn wait(path: Option<&Path>, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    let mut guard = files();
    let busy = |f: &Files| match path {
        Some(p) => f.files.get(p).is_some_and(File::busy),
        None => f.files.values().any(File::busy),
    };
    if !busy(&guard) {
        return true;
    }
    guard.waiting += 1;
    FILES.1.notify_all();
    while busy(&guard) {
        let Some(left) = end.checked_duration_since(Instant::now()) else {
            break;
        };
        guard = FILES
            .1
            .wait_timeout(guard, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    guard.waiting -= 1;
    !busy(&guard)
}

/// How often the file at `path` was written in this process.
pub(super) fn writes(path: &Path) -> u64 {
    files().files.get(path).map_or(0, |f| f.writes)
}

fn run() {
    loop {
        let mut guard = files();
        while !guard.files.values().any(|f| f.due) {
            guard = FILES.1.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        let end = Instant::now() + TOGETHER;
        while guard.waiting == 0
            && let Some(left) = end.checked_duration_since(Instant::now())
        {
            guard = FILES
                .1
                .wait_timeout(guard, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        drop(guard);
        while write_one() {}
    }
}

/// Writes one file that is due; whether there was one.
fn write_one() -> bool {
    let mut guard = files();
    let Some((path, file)) = guard.files.iter_mut().find(|(_, f)| f.due) else {
        return false;
    };
    let path = path.clone();
    let changes = std::mem::take(&mut file.changes);
    let held = file.held.take().unwrap_or_default();
    (file.due, file.writing) = (false, true);
    drop(guard);

    let (held, written) = match read(&path) {
        // It may be whole: what it holds isn't ours to replace (GF780).
        Err(Unread::Failed) => (held, false),
        found => {
            let aside = match &found {
                Err(Unread::Damaged(bytes)) => keep_aside(&path, bytes),
                _ => Ok(()),
            };
            let mut items = found.unwrap_or(held);
            for (key, value) in &changes {
                match value {
                    Some(v) => {
                        items.insert(key.clone(), Value::String(v.clone()));
                    }
                    None => {
                        items.shift_remove(key);
                    }
                }
            }
            let written = aside.and_then(|()| write(&path, &items)).is_ok();
            (items, written)
        }
    };

    let mut guard = files();
    let file = &mut guard.files[&path];
    file.held = Some(held);
    file.writing = false;
    if written {
        file.writes += 1;
    } else {
        // The newer change of a key wins.
        for (key, value) in changes {
            file.changes.entry(key).or_insert(value);
        }
    }
    drop(guard);
    FILES.1.notify_all();
    true
}

/// Why a file gave no items.
pub(super) enum Unread {
    Missing,
    /// Not a JSON object: what it holds.
    Damaged(Vec<u8>),
    /// The read itself failed (too many open files, no permission).
    Failed,
}

/// The file's object, other values than texts included.
pub(super) fn read(path: &Path) -> Result<Map<String, Value>, Unread> {
    let bytes = std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Unread::Missing,
        _ => Unread::Failed,
    })?;
    serde_json::from_slice(&bytes).map_err(|_| Unread::Damaged(bytes))
}

/// Keeps a damaged file's bytes beside it, under the first free name
/// (`local-storage.json.damaged-1`), before it is written anew.
fn keep_aside(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    for n in 1..=100 {
        let aside = path.with_extension(format!("json.damaged-{n}"));
        match std::fs::read(&aside) {
            // Kept by an earlier try whose write failed.
            Ok(kept) if kept == bytes => return Ok(()),
            Ok(_) => continue,
            Err(_) => {}
        }
        match std::fs::File::create_new(&aside) {
            Ok(mut file) => {
                return file.write_all(bytes).inspect_err(|_| {
                    let _ = std::fs::remove_file(&aside);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// Over a temporary file, so a reader never sees half of it.
fn write(path: &Path, items: &Map<String, Value>) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(items)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}
