//! Transcript loads for `GET /api/sessions/transcript/:id` and
//! `GET /api/sessions/:id/transcript` (F03): `getSessionMessages` over a
//! transcript file, through [`crate::transcript_index`]'s plan, with the
//! plan cached per file.
//!
//! A cold load reads the file whole (as the SDK's `readFile` does), plans
//! it, and builds the messages it returns from that one buffer, so its
//! answer is one consistent snapshot. The plan is then cached under the
//! file's path, keyed by what `stat` says of it (device, inode, size, and
//! the modification and change times, to the nanosecond): an append, a
//! truncation, a rewrite of the same size, or another file moved into its
//! place misses. A warm load re-reads only the lines its messages come
//! from (`pread`), checks each still parses to the message the plan
//! expects, and checks `fstat` again afterwards; if anything moved, it
//! falls back to a cold load. Concurrent cold loads of one file wait for
//! the first instead of each reading it.
//!
//! The cache holds plans only (32 bytes and a uuid per message, about
//! 2 MB for a 30 000-message session), [`BUDGET`] bytes in all, least
//! recently used out first.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use claudius_agent::js;
use serde_json::Value;

use crate::transcript_index::{self, Facts, Plan, decode};

/// The cache's memory bound: the plans' heap bytes, all files together.
pub const BUDGET: usize = 32 << 20;
/// At most this many files.
const MAX_FILES: usize = 512;
/// Below this many bytes of lines the messages are built on one thread.
const PARALLEL_BYTES: usize = 2 << 20;

/// What `stat` says of a file: a plan is only reused for the same answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileKey {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

impl FileKey {
    /// `None` for anything but a regular file (never cached).
    fn of(meta: &std::fs::Metadata) -> Option<FileKey> {
        if !meta.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(FileKey {
                dev: meta.dev(),
                ino: meta.ino(),
                size: meta.size(),
                mtime: (meta.mtime(), meta.mtime_nsec()),
                ctime: (meta.ctime(), meta.ctime_nsec()),
            })
        }
        #[cfg(not(unix))]
        {
            let t = |r: io::Result<std::time::SystemTime>| {
                r.ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or((0, 0), |d| (d.as_secs() as i64, d.subsec_nanos() as i64))
            };
            Some(FileKey {
                dev: 0,
                ino: 0,
                size: meta.len(),
                mtime: t(meta.modified()),
                ctime: t(meta.created()),
            })
        }
    }
}

/// One file's plan, as cached.
struct Planned {
    key: FileKey,
    plan: Plan,
    /// Collected by the first load that wants them.
    facts: Option<Arc<Facts>>,
    /// The items left without system messages, made on first use.
    no_system: OnceLock<Vec<u32>>,
}

impl Planned {
    fn view(&self, include_system: bool) -> View<'_> {
        View {
            plan: &self.plan,
            pick: (!include_system).then(|| {
                self.no_system
                    .get_or_init(|| {
                        (0..self.plan.items.len() as u32)
                            .filter(|&i| !self.plan.items[i as usize].system)
                            .collect()
                    })
                    .as_slice()
            }),
        }
    }
    fn heap_bytes(&self) -> usize {
        // A copied line's two ids and its own, with their map entry.
        let forked = self.facts.as_ref().map_or(0, |f| f.forked.len() * 200);
        self.plan.heap_bytes()
            + forked
            + self
                .no_system
                .get()
                .map_or(0, |v| v.capacity() * std::mem::size_of::<u32>())
    }
}

/// The messages with or without the system ones.
struct View<'a> {
    plan: &'a Plan,
    pick: Option<&'a [u32]>,
}

impl View<'_> {
    fn len(&self) -> usize {
        self.pick.map_or(self.plan.items.len(), <[u32]>::len)
    }
    fn item(&self, i: usize) -> usize {
        self.pick.map_or(i, |p| p[i] as usize)
    }
    fn position(&self, uuid: &str) -> Option<usize> {
        (0..self.len()).find(|&i| self.plan.uuid(self.item(i)) == uuid)
    }
}

#[derive(Default)]
struct Cache {
    files: HashMap<PathBuf, (Arc<Planned>, u64)>,
    tick: u64,
    bytes: usize,
    /// One lock per file being planned, so concurrent cold loads share.
    building: HashMap<PathBuf, Arc<Mutex<()>>>,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

fn cache() -> std::sync::MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

impl Cache {
    fn get(&mut self, path: &Path, key: FileKey) -> Option<Arc<Planned>> {
        self.tick += 1;
        let tick = self.tick;
        let (p, used) = self.files.get_mut(path)?;
        if p.key != key {
            return None;
        }
        *used = tick;
        Some(p.clone())
    }

    fn remove(&mut self, path: &Path) {
        if let Some((p, _)) = self.files.remove(path) {
            self.bytes = self.bytes.saturating_sub(p.heap_bytes());
        }
    }

    fn insert(&mut self, path: &Path, p: Arc<Planned>) {
        self.remove(path);
        let bytes = p.heap_bytes();
        if bytes > BUDGET {
            return;
        }
        while !self.files.is_empty()
            && (self.bytes + bytes > BUDGET || self.files.len() >= MAX_FILES)
        {
            let oldest = self
                .files
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| k.clone())
                .expect("not empty");
            self.remove(&oldest);
        }
        self.tick += 1;
        self.bytes += bytes;
        self.files.insert(path.to_owned(), (p, self.tick));
    }
}

/// Where a snapshot's lines are.
enum Lines {
    /// The cold load's buffer.
    Buffer(Vec<u8>),
    /// The open file, for a cached plan.
    File(File),
}

/// A plan and the lines it reads.
struct Snapshot {
    planned: Arc<Planned>,
    lines: Lines,
    path: PathBuf,
}

/// The file changed under a cached plan.
pub(crate) struct Stale;

/// A transcript's messages, system ones included, as a live chat reads them:
/// which there are, and those it asks for.
pub(crate) struct Live<'a>(&'a Snapshot);

impl Live<'_> {
    pub fn len(&self) -> usize {
        self.0.planned.plan.items.len()
    }
    pub fn uuid(&self, i: usize) -> &str {
        self.0.planned.plan.uuid(i)
    }
    /// `Date.parse` of the message's `timestamp`.
    pub fn at(&self, i: usize) -> Option<i64> {
        self.0.planned.plan.items[i].at
    }
    /// The file's facts, when [`live`] was asked for them.
    pub fn facts(&self) -> Option<Arc<Facts>> {
        self.0.planned.facts.clone()
    }
    /// The messages at `picked`, in that order.
    pub fn build(&self, picked: &[usize]) -> Result<Vec<Value>, Stale> {
        if picked.is_empty() {
            return Ok(vec![]);
        }
        self.0.build(picked)
    }
}

impl Snapshot {
    /// Append the messages `range` of `view` to `out` as JSON (`,`-joined).
    fn write(
        &self,
        include_system: bool,
        range: std::ops::Range<usize>,
        out: &mut String,
    ) -> Result<(), Stale> {
        let view = self.planned.view(include_system);
        let items: Vec<usize> = range.map(|i| view.item(i)).collect();
        let runs = self.par_runs(&items, |run| {
            let mut s = String::new();
            let mut scratch = Vec::new();
            for (n, &i) in run.iter().enumerate() {
                if n > 0 {
                    s.push(',');
                }
                s.push_str(&js::stringify(&self.message(i, &mut scratch)?));
            }
            Ok(s)
        })?;
        self.still_same()?;
        out.reserve(runs.iter().map(|r| r.len() + 1).sum());
        for (n, run) in runs.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            out.push_str(run);
        }
        Ok(())
    }

    fn values(&self, include_system: bool) -> Result<Vec<Value>, Stale> {
        let view = self.planned.view(include_system);
        let items: Vec<usize> = (0..view.len()).map(|i| view.item(i)).collect();
        self.build(&items)
    }

    /// The messages of `items` (plan indices).
    fn build(&self, items: &[usize]) -> Result<Vec<Value>, Stale> {
        let runs = self.par_runs(items, |run| {
            let mut scratch = Vec::new();
            run.iter()
                .map(|&i| self.message(i, &mut scratch))
                .collect::<Result<Vec<_>, _>>()
        })?;
        self.still_same()?;
        Ok(runs.into_iter().flatten().collect())
    }

    /// `f` over runs of `items` (plan indices) in order: one run, or one
    /// per thread when their lines are big.
    fn par_runs<T: Send>(
        &self,
        items: &[usize],
        f: impl Fn(&[usize]) -> Result<T, Stale> + Sync,
    ) -> Result<Vec<T>, Stale> {
        let plan = &self.planned.plan;
        let bytes: usize = items.iter().map(|&i| plan.items[i].len).sum();
        let n = if bytes >= PARALLEL_BYTES {
            transcript_index::workers()
        } else {
            1
        };
        if n <= 1 || items.len() < 2 {
            return Ok(vec![f(items)?]);
        }
        // Runs of about equal bytes.
        let per = bytes / n + 1;
        let mut runs: Vec<&[usize]> = Vec::with_capacity(n);
        let (mut from, mut acc) = (0, 0);
        for (k, &i) in items.iter().enumerate() {
            acc += plan.items[i].len;
            if acc >= per {
                runs.push(&items[from..=k]);
                (from, acc) = (k + 1, 0);
            }
        }
        if from < items.len() {
            runs.push(&items[from..]);
        }
        std::thread::scope(|s| {
            let handles: Vec<_> = runs.iter().map(|run| s.spawn(|| f(run))).collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                .collect()
        })
    }

    fn message(&self, i: usize, scratch: &mut Vec<u8>) -> Result<Value, Stale> {
        let item = self.planned.plan.items[i];
        let bytes = match &self.lines {
            Lines::Buffer(b) => &b[item.start..item.start + item.len],
            Lines::File(f) => {
                scratch.resize(item.len, 0);
                read_at(f, scratch, item.start as u64).map_err(|_| Stale)?;
                crate::read_meter::note(&self.path, |r| r.bytes += item.len as u64);
                &scratch[..]
            }
        };
        crate::read_meter::note(&self.path, |r| r.built += 1);
        self.planned.plan.message(i, &decode(bytes)).ok_or(Stale)
    }

    /// A cached plan's file still is what the plan was made from.
    fn still_same(&self) -> Result<(), Stale> {
        match &self.lines {
            Lines::Buffer(_) => Ok(()),
            Lines::File(f) => match f.metadata().ok().as_ref().and_then(FileKey::of) {
                Some(k) if k == self.planned.key => Ok(()),
                _ => Err(Stale),
            },
        }
    }
}

#[cfg(unix)]
fn read_at(f: &File, buf: &mut [u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, at)
}

#[cfg(not(unix))]
fn read_at(f: &File, buf: &mut [u8], at: u64) -> io::Result<()> {
    use std::io::{Seek, SeekFrom};
    let mut f = f;
    f.seek(SeekFrom::Start(at))?;
    f.read_exact(buf)
}

/// Read and plan `file` (opened at `path`), caching the plan when the file
/// held still while it was read.
fn plan_cold(path: &Path, mut file: File, want_facts: bool) -> io::Result<Snapshot> {
    #[cfg(test)]
    tests::count_cold(path);
    let before = file.metadata()?;
    // `std::fs::read`: the size as a hint, then to the end.
    let mut buf = Vec::new();
    buf.try_reserve_exact(usize::try_from(before.len()).unwrap_or(0))
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    file.read_to_end(&mut buf)?;
    crate::read_meter::whole(path, buf.len());
    #[cfg(test)]
    tests::after_read(path);
    let (plan, facts) = if want_facts {
        // `<session id>.jsonl`
        let id = path.file_stem().unwrap_or_default().to_string_lossy();
        let (plan, facts) = transcript_index::plan_and_facts(&buf, &id);
        (plan, Some(Arc::new(facts)))
    } else {
        (transcript_index::plan(&buf), None)
    };
    let key = FileKey::of(&before);
    let planned = Arc::new(Planned {
        key: key.unwrap_or(FileKey {
            dev: 0,
            ino: 0,
            size: 0,
            mtime: (0, 0),
            ctime: (0, 0),
        }),
        plan,
        facts,
        no_system: OnceLock::new(),
    });
    let after = file.metadata().ok();
    if let Some(key) = key
        && buf.len() as u64 == key.size
        && after.as_ref().and_then(FileKey::of) == Some(key)
    {
        cache().insert(path, planned.clone());
    }
    Ok(Snapshot {
        planned,
        lines: Lines::Buffer(buf),
        path: path.to_owned(),
    })
}

/// The snapshot of `path` to answer from: the cached plan when the file is
/// unchanged (and has the facts, if wanted), else a cold load. `fresh` skips
/// the cache.
fn snapshot(path: &Path, fresh: bool, want_facts: bool) -> io::Result<Snapshot> {
    let file = File::open(path)?;
    let key = FileKey::of(&file.metadata()?);
    let Some(key) = key else {
        return plan_cold(path, file, want_facts);
    };
    let cached = |file: File| -> Result<Snapshot, File> {
        match cache().get(path, key) {
            Some(planned) if !fresh && (!want_facts || planned.facts.is_some()) => Ok(Snapshot {
                planned,
                lines: Lines::File(file),
                path: path.to_owned(),
            }),
            _ => Err(file),
        }
    };
    let file = match cached(file) {
        Ok(s) => return Ok(s),
        Err(f) => f,
    };
    // One cold load per file at a time; the others then hit the cache.
    let lock = cache().building.entry(path.to_owned()).or_default().clone();
    let building = lock.lock().unwrap_or_else(|e| e.into_inner());
    let out = match cached(file) {
        Ok(s) => Ok(s),
        Err(file) => plan_cold(path, file, want_facts),
    };
    drop(building);
    // Clones are only made and dropped under the cache's lock, so the last
    // one out sees the map's alone.
    let mut c = cache();
    drop(lock);
    if c.building
        .get(path)
        .is_some_and(|l| Arc::strong_count(l) == 1)
    {
        c.building.remove(path);
    }
    out
}

/// Run `f` over a snapshot of `path`, again from a cold load if a cached
/// plan turns out stale.
fn with_snapshot<T>(
    path: &Path,
    want_facts: bool,
    mut f: impl FnMut(&Snapshot) -> Result<T, Stale>,
) -> io::Result<T> {
    let snap = snapshot(path, false, want_facts)?;
    if let Ok(v) = f(&snap) {
        return Ok(v);
    }
    cache().remove(&snap.path);
    let snap = snapshot(path, true, want_facts)?;
    f(&snap).map_err(|_| io::Error::other("transcript changed while read"))
}

/// What a chat's start asks of its transcript besides the messages, or `None`
/// when it can't be read. One pass answers for all of them, and for the
/// replay, as long as the file stays as it is.
pub(crate) fn facts(path: &Path) -> Option<Arc<Facts>> {
    snapshot(path, false, true).ok()?.planned.facts.clone()
}

/// `f` over the messages of `path`, from the cached plan when the file is
/// unchanged. It runs again when the file changed meanwhile, so it only
/// collects; what it returns is acted on afterwards.
pub(crate) fn live<T>(
    path: &Path,
    want_facts: bool,
    mut f: impl FnMut(&Live<'_>) -> Result<T, Stale>,
) -> io::Result<T> {
    with_snapshot(path, want_facts, |s| f(&Live(s)))
}

/// `getSessionMessages` over `path`: the messages, or `Err` where the SDK's
/// read fails (callers answer `[]`).
pub fn values(path: &Path, include_system: bool) -> io::Result<Vec<Value>> {
    with_snapshot(path, false, |s| s.values(include_system))
}

/// [`values`] as `JSON.stringify` writes the array's items (`,`-joined,
/// without the brackets), appended to `out`.
pub fn write_all(path: &Path, include_system: bool, out: &mut String) -> io::Result<()> {
    let at = out.len();
    with_snapshot(path, false, |s| {
        out.truncate(at);
        let len = s.planned.view(include_system).len();
        s.write(include_system, 0..len, out)
    })
}

/// The paged route's page: messages `[start, end)` of `len`, where `end` is
/// the index of `before` (or `len`), and whether older ones remain. With a
/// fractional `limit` the TS `start` is fractional: `slice` truncates it
/// while `hasMore` (`start > 0`) does not.
pub fn page_bounds(end: usize, limit: f64) -> (usize, usize, bool) {
    let start = (end as f64 - limit).max(0.0);
    (start as usize, end, start > 0.0)
}

/// One page of messages.
#[derive(Debug, PartialEq, Eq)]
pub enum Page {
    /// The messages as JSON (`,`-joined) and `hasMore`.
    Found { messages: String, has_more: bool },
    /// `before` isn't one of the messages.
    BeforeNotFound,
}

/// The `limit` messages before the one whose `uuid` is `before` (or the
/// last `limit`), built from their lines only when the plan is cached.
pub fn page(
    path: &Path,
    include_system: bool,
    before: Option<&str>,
    limit: f64,
) -> io::Result<Page> {
    with_snapshot(path, false, |s| {
        let view = s.planned.view(include_system);
        let end = match before {
            Some(b) => match view.position(b) {
                Some(i) => i,
                None => return Ok(Page::BeforeNotFound),
            },
            None => view.len(),
        };
        let (start, end, has_more) = page_bounds(end, limit);
        let mut messages = String::new();
        s.write(include_system, start..end, &mut messages)?;
        Ok(Page::Found { messages, has_more })
    })
}

/// [`page`] over the messages of `getSessionMessages` when there is no
/// transcript to read (`[]`).
pub fn empty_page(before: Option<&str>, limit: f64) -> Page {
    if before.is_some() {
        return Page::BeforeNotFound;
    }
    let (_, _, has_more) = page_bounds(0, limit);
    Page::Found {
        messages: String::new(),
        has_more,
    }
}

/// Drop every cached plan (tests).
#[doc(hidden)]
pub fn clear() {
    let mut c = cache();
    c.files.clear();
    c.bytes = 0;
}

/// Cached files and their bytes (tests).
#[doc(hidden)]
pub fn stats() -> (usize, usize) {
    let c = cache();
    (c.files.len(), c.bytes)
}

/// Whether `path` has a cached plan (tests).
#[doc(hidden)]
pub fn is_cached(path: &Path) -> bool {
    cache().files.contains_key(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    static COLD: LazyLock<Mutex<HashMap<PathBuf, usize>>> = LazyLock::new(Mutex::default);

    pub(super) fn count_cold(path: &Path) {
        *COLD.lock().unwrap().entry(path.to_owned()).or_default() += 1;
    }

    fn colds(path: &Path) -> usize {
        COLD.lock().unwrap().get(path).copied().unwrap_or(0)
    }

    /// A file that gets a line appended right after its next cold read,
    /// before the second `fstat`.
    static TOUCH: LazyLock<Mutex<Option<PathBuf>>> = LazyLock::new(Mutex::default);

    pub(super) fn after_read(path: &Path) {
        let mut touch = TOUCH.lock().unwrap();
        if touch.as_deref() == Some(path) {
            *touch = None;
            let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            let late = line("h900", Some("h003"), "user", "touched") + "\n";
            std::io::Write::write_all(&mut f, late.as_bytes()).unwrap();
        }
    }

    #[test]
    fn a_file_that_changes_during_a_cold_read_is_not_cached() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        std::fs::write(&path, chain('h', 4)).unwrap();
        let want = reference(&path, true);
        *TOUCH.lock().unwrap() = Some(path.clone());
        // The answer is the bytes as read, but their plan isn't kept.
        assert_eq!(full(&path), want);
        assert!(TOUCH.lock().unwrap().is_none(), "touched");
        assert!(!is_cached(&path));
        assert!(full(&path).contains("touched"));
        assert!(is_cached(&path));
    }

    #[cfg(unix)]
    #[test]
    fn the_key_sees_each_kind_of_change() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        let key = |p: &Path| FileKey::of(&std::fs::metadata(p).unwrap()).unwrap();
        std::fs::write(&path, "abc\n").unwrap();
        let k0 = key(&path);
        assert!(k0.dev != 0 && k0.ino != 0, "{k0:?}");
        // An append: the size.
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut f, b"d\n").unwrap();
        drop(f);
        let k1 = key(&path);
        assert_ne!(k1.size, k0.size);
        // A new mtime at the same size.
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        let set = |t| {
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(t).unwrap();
        };
        set(mtime + std::time::Duration::from_secs(5));
        let k2 = key(&path);
        assert_eq!(k2.size, k1.size);
        assert_ne!(k2.mtime, k1.mtime);
        // The old mtime put back: the change time.
        set(mtime);
        let k3 = key(&path);
        assert_eq!((k3.size, k3.mtime), (k1.size, k1.mtime));
        assert_ne!(k3.ctime, k1.ctime);
        // Another file moved into its place: the inode.
        let other = tmp.path().join("other");
        std::fs::write(&other, "abc\nd\n").unwrap();
        std::fs::rename(&other, &path).unwrap();
        let k4 = key(&path);
        assert_eq!((k4.dev, k4.size), (k3.dev, k3.size));
        assert_ne!(k4.ino, k3.ino);
        // Not a regular file.
        assert!(FileKey::of(&std::fs::metadata(tmp.path()).unwrap()).is_none());
    }

    #[test]
    fn concurrent_cold_loads_read_the_file_once() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        std::fs::write(&path, chain('g', 3000)).unwrap();
        let want = reference(&path, true);
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|s| {
            let hs: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        barrier.wait();
                        full(&path)
                    })
                })
                .collect();
            for h in hs {
                assert!(h.join().unwrap() == want);
            }
        });
        assert_eq!(colds(&path), 1);
        assert!(
            !cache().building.contains_key(&path),
            "the build lock is dropped"
        );
        full(&path);
        assert_eq!(colds(&path), 1, "then warm");
    }

    #[test]
    fn the_build_lock_stays_while_another_load_holds_it() {
        // A load that leaves while another still waits on the file's build
        // lock keeps it in the map, so a third arrival queues on the same
        // lock instead of starting a second cold read.
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        std::fs::write(&path, chain('k', 4)).unwrap();
        let waiting = cache().building.entry(path.clone()).or_default().clone();
        full(&path);
        assert_eq!(colds(&path), 1);
        assert!(
            cache()
                .building
                .get(&path)
                .is_some_and(|l| Arc::ptr_eq(l, &waiting)),
            "still the waiting load's lock"
        );
        cache().building.remove(&path);
    }

    fn line(uuid: &str, parent: Option<&str>, ty: &str, text: &str) -> String {
        serde_json::json!({"type": ty, "uuid": uuid, "parentUuid": parent, "message": {"role": ty, "content": text}})
            .to_string()
    }

    /// A chain of `n` turns whose uuids start with `tag` (one char).
    fn chain(tag: char, n: usize) -> String {
        let mut out = String::new();
        let mut parent: Option<String> = None;
        for i in 0..n {
            let id = format!("{tag}{i:03}");
            let ty = if i % 2 == 0 { "user" } else { "assistant" };
            out.push_str(&line(
                &id,
                parent.as_deref(),
                ty,
                &format!("{tag} says {i}"),
            ));
            out.push('\n');
            parent = Some(id);
        }
        out
    }

    fn reference(path: &Path, include_system: bool) -> String {
        let text = String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned();
        let all = crate::transcript::reference_session_messages(&text, include_system);
        let s = js::stringify(&Value::Array(all));
        s[1..s.len() - 1].to_owned()
    }

    fn full(path: &Path) -> String {
        let mut out = String::new();
        write_all(path, true, &mut out).unwrap();
        out
    }

    #[test]
    fn a_plan_whose_lines_moved_is_not_trusted() {
        // Same line layout and length, other uuids and texts: only the
        // per-line uuid check can tell a wrong plan from the right one.
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        let (a, b) = (chain('a', 6), chain('b', 6));
        assert_eq!(a.len(), b.len());
        std::fs::write(&path, &a).unwrap();
        let wrong = transcript_index::plan(a.as_bytes());
        std::fs::write(&path, &b).unwrap();
        let key = FileKey::of(&std::fs::metadata(&path).unwrap()).unwrap();
        cache().insert(
            &path,
            Arc::new(Planned {
                key,
                plan: wrong,
                facts: None,
                no_system: OnceLock::new(),
            }),
        );
        assert_eq!(full(&path), reference(&path, true));
        assert!(full(&path).contains("b says 5"));
        // The cold load replaced the wrong plan.
        assert!(is_cached(&path));
        assert_eq!(full(&path), reference(&path, true));
    }

    #[test]
    fn a_file_that_changes_during_a_warm_read_is_stale() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        std::fs::write(&path, chain('c', 4)).unwrap();
        full(&path);
        let snap = snapshot(&path, false, false).unwrap();
        assert!(matches!(snap.lines, Lines::File(_)), "cached");
        let mut out = String::new();
        assert!(snap.write(true, 0..4, &mut out).is_ok());
        // An append leaves the planned lines as they were; only the second
        // `fstat` sees it.
        let mut more = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(
            &mut more,
            line("c900", Some("c003"), "user", "late").as_bytes(),
        )
        .unwrap();
        assert!(snap.write(true, 0..4, &mut String::new()).is_err());
        assert!(snap.values(true).is_err());
        assert!(full(&path).contains("late"));
    }

    #[test]
    fn a_fresh_snapshot_skips_the_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        std::fs::write(&path, chain('d', 3)).unwrap();
        full(&path);
        assert!(matches!(
            snapshot(&path, false, false).unwrap().lines,
            Lines::File(_)
        ));
        assert!(matches!(
            snapshot(&path, true, false).unwrap().lines,
            Lines::Buffer(_)
        ));
    }

    fn planned(n: usize) -> Arc<Planned> {
        let text = chain('e', n);
        Arc::new(Planned {
            key: FileKey {
                dev: 1,
                ino: n as u64,
                size: 0,
                mtime: (0, 0),
                ctime: (0, 0),
            },
            plan: transcript_index::plan(text.as_bytes()),
            facts: None,
            no_system: OnceLock::new(),
        })
    }

    /// A plan holding about `bytes` of heap.
    fn sized(bytes: usize) -> Arc<Planned> {
        let mut plan = transcript_index::Plan::default();
        plan.items
            .reserve_exact(bytes / std::mem::size_of::<transcript_index::Item>());
        Arc::new(Planned {
            key: planned(1).key,
            plan,
            facts: None,
            no_system: OnceLock::new(),
        })
    }

    #[test]
    fn the_least_recently_used_plan_goes_first() {
        let mut c = Cache::default();
        let per = sized(BUDGET / 8).heap_bytes();
        let fit = BUDGET / per;
        assert_eq!(fit, 8, "{per}");
        for i in 0..fit {
            c.insert(Path::new(&format!("/p{i}")), sized(BUDGET / 8));
        }
        assert_eq!(c.files.len(), fit);
        assert!(c.bytes <= BUDGET);
        // `/p0` is used again, so `/p1` is the oldest.
        let key = c.files[Path::new("/p0")].0.key;
        assert!(c.get(Path::new("/p0"), key).is_some());
        c.insert(Path::new("/new"), sized(BUDGET / 8));
        assert!(c.bytes <= BUDGET, "{} > {BUDGET}", c.bytes);
        assert_eq!(c.files.len(), fit);
        assert!(c.files.contains_key(Path::new("/p0")));
        assert!(!c.files.contains_key(Path::new("/p1")));
        assert!(c.files.contains_key(Path::new("/new")));
        // A plan twice the size pushes out the next two oldest.
        c.insert(Path::new("/big"), sized(BUDGET / 4));
        assert!(!c.files.contains_key(Path::new("/p2")));
        assert!(!c.files.contains_key(Path::new("/p3")));
        assert!(c.files.contains_key(Path::new("/p4")));
        // The byte count follows the files held.
        let sum: usize = c.files.values().map(|(p, _)| p.heap_bytes()).sum();
        assert_eq!(c.bytes, sum);
        assert!(c.bytes <= BUDGET);
        // Another key for the same path misses.
        let mut other = key;
        other.size += 1;
        assert!(c.get(Path::new("/p0"), other).is_none());
        // Re-inserting a path replaces it without counting it twice.
        c.insert(Path::new("/p0"), planned(40));
        let sum: usize = c.files.values().map(|(p, _)| p.heap_bytes()).sum();
        assert_eq!(c.bytes, sum);
    }

    #[test]
    fn the_file_count_is_bounded_too() {
        let mut c = Cache::default();
        let small = planned(1);
        for i in 0..MAX_FILES + 10 {
            c.insert(Path::new(&format!("/f{i}")), small.clone());
        }
        assert_eq!(c.files.len(), MAX_FILES);
        assert!(
            c.files
                .contains_key(Path::new(&format!("/f{}", MAX_FILES + 9)))
        );
        assert!(!c.files.contains_key(Path::new("/f0")));
    }

    #[test]
    fn a_plan_over_the_budget_is_not_kept() {
        let mut c = Cache::default();
        c.insert(Path::new("/a"), planned(2));
        let mut huge = transcript_index::Plan::default();
        huge.items
            .reserve_exact(BUDGET / std::mem::size_of::<transcript_index::Item>() + 1);
        c.insert(
            Path::new("/huge"),
            Arc::new(Planned {
                key: planned(1).key,
                plan: huge,
                facts: None,
                no_system: OnceLock::new(),
            }),
        );
        assert!(!c.files.contains_key(Path::new("/huge")));
        assert!(c.files.contains_key(Path::new("/a")));
    }

    #[test]
    fn page_bounds_follow_the_ts_slice() {
        assert_eq!(page_bounds(5, 50.0), (0, 5, false));
        assert_eq!(page_bounds(5, 2.0), (3, 5, true));
        assert_eq!(page_bounds(5, 5.0), (0, 5, false));
        assert_eq!(page_bounds(5, 2.5), (2, 5, true));
        assert_eq!(page_bounds(3, 2.5), (0, 3, true), "start 0.5");
        assert_eq!(page_bounds(0, 1.0), (0, 0, false));
        assert_eq!(
            empty_page(None, 50.0),
            Page::Found {
                messages: String::new(),
                has_more: false
            }
        );
        assert_eq!(empty_page(Some("x"), 50.0), Page::BeforeNotFound);
    }
}
