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
//! A live chat's file grows with every message, and its plan with it: for a
//! big one the lines are kept as read ([`Growing`]), and only what was
//! appended is read next time. That holds while it is the same file, bigger,
//! with the same bytes just before the place read up to; anything else is
//! read whole again.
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

use crate::transcript_index::{self, Facts, Parsed, Plan, decode};

/// The cache's memory bound: the plans' heap bytes, all files together.
pub const BUDGET: usize = 32 << 20;
/// At most this many files.
const MAX_FILES: usize = 512;
/// The bound of what is kept to grow plans, all files together: about
/// 20 MB for a transcript of 100 MB.
const GROWING_BUDGET: usize = 128 << 20;
/// A smaller transcript is read whole each time: that takes about 1 ms.
const GROW_FROM: u64 = 1 << 20;
/// How many bytes before the place read up to must still be the same.
const GUARD: usize = 4 << 10;
/// Below this many bytes of lines the messages are built on one thread.
const PARALLEL_BYTES: usize = 2 << 20;

/// What `stat` says of a file: a plan is only reused for the same answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileKey {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

impl FileKey {
    /// `None` for anything but a regular file (never cached).
    pub(crate) fn of(meta: &std::fs::Metadata) -> Option<FileKey> {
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

/// The bytes of a file that end at `upto`.
struct Guard {
    upto: u64,
    bytes: Box<[u8]>,
}

impl Guard {
    /// For `src`, the file from `base` on, read up to `upto`.
    fn of(src: &[u8], base: u64, upto: u64) -> Arc<Guard> {
        let end = (upto - base) as usize;
        Arc::new(Guard {
            upto,
            bytes: src[end.saturating_sub(GUARD)..end].into(),
        })
    }
    fn start(&self) -> u64 {
        self.upto - self.bytes.len() as u64
    }
}

/// A transcript as read so far, for what is appended to it.
struct Growing {
    /// The file when it was read.
    key: FileKey,
    /// Just before the end of its last whole line.
    guard: Arc<Guard>,
    parsed: Parsed,
    /// The plan of `parsed`.
    plan: Option<Arc<Plan>>,
}

impl Growing {
    fn heap_bytes(&self) -> usize {
        self.parsed.heap_bytes() + self.plan.as_ref().map_or(0, |p| p.heap_bytes()) + GUARD
    }

    /// Read what `file` has more, and plan it. `None` when it isn't the file
    /// read before with something appended (or can't be read).
    fn read(mut self, path: &Path, file: &File) -> Option<(Growing, Planned)> {
        let before = FileKey::of(&file.metadata().ok()?)?;
        let same_file = (before.dev, before.ino) == (self.key.dev, self.key.ino);
        if !same_file || !(before == self.key || before.size > self.key.size) {
            return None;
        }
        let base = self.guard.start();
        let mut src = vec![0; usize::try_from(before.size.checked_sub(base)?).ok()?];
        read_at(file, &mut src, base).ok()?;
        crate::read_meter::note(path, |r| r.bytes += src.len() as u64);
        #[cfg(test)]
        tests::after_read(path);
        let key = read_as(before, FileKey::of(&file.metadata().ok()?)?, before.size)?;
        let new = src.strip_prefix(&*self.guard.bytes)?;
        let (lines, tail) = new.split_at(transcript_index::whole_lines(new));
        let upto = self.guard.upto + lines.len() as u64;
        if self
            .parsed
            .grow(lines, usize::try_from(self.guard.upto).ok()?)
        {
            self.plan = None;
        }
        let plan = if tail.is_empty() {
            let known = self.plan.take();
            let plan = known.unwrap_or_else(|| Arc::new(self.parsed.plan()));
            self.plan = Some(plan.clone());
            plan
        } else {
            Arc::new(self.parsed.plan_with(tail, usize::try_from(upto).ok()?))
        };
        self.guard = Guard::of(&src, base, upto);
        self.key = key;
        let planned = Planned {
            key,
            plan,
            facts: None,
            guard: Some(self.guard.clone()),
            no_system: OnceLock::new(),
        };
        Some((self, planned))
    }
}

/// The key of a file read up to `size`, when all that can have happened from
/// `before` the read to `after` it is an append.
fn read_as(before: FileKey, after: FileKey, size: u64) -> Option<FileKey> {
    let same_file = (before.dev, before.ino) == (after.dev, after.ino);
    let held = before == after || after.size > before.size;
    if !same_file || !held || after.size < size {
        return None;
    }
    // The end of a file that has grown since is read next time.
    Some(if after.size == size {
        after
    } else {
        FileKey { size, ..before }
    })
}

/// One file's plan, as cached.
struct Planned {
    key: FileKey,
    plan: Arc<Plan>,
    /// Of a plan that can grow.
    guard: Option<Arc<Guard>>,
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
    /// Least recently used first.
    growing: Vec<(PathBuf, Growing)>,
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

    fn take_growing(&mut self, path: &Path) -> Option<Growing> {
        let i = self.growing.iter().position(|(p, _)| p == path)?;
        Some(self.growing.remove(i).1)
    }

    fn keep_growing(&mut self, path: &Path, g: Growing, budget: usize) {
        self.take_growing(path);
        let mut bytes = g.heap_bytes();
        if bytes > budget {
            return;
        }
        let mut fits = |(_, g): &(PathBuf, Growing)| {
            bytes += g.heap_bytes();
            bytes <= budget
        };
        let kept = self.growing.iter().rev().take_while(|g| fits(g)).count();
        self.growing.drain(..self.growing.len() - kept);
        self.growing.push((path.to_owned(), g));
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

/// What a reader asks for besides the messages.
#[derive(Clone, Copy, Default)]
struct Ask {
    facts: bool,
    /// Keep a file of this size or more as [`Growing`], and take messages
    /// from one that only grew meanwhile.
    grow_from: Option<u64>,
}

/// A plan and the lines it reads.
struct Snapshot {
    ask: Ask,
    planned: Arc<Planned>,
    lines: Lines,
    path: PathBuf,
}

/// The file changed under a cached plan.
pub(crate) enum Stale {
    /// Its size or times did.
    Moved,
    /// A line isn't there any more.
    Wrong,
}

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
    /// The same, each with the program that wrote it, as its record says.
    pub fn build_named(&self, picked: &[usize]) -> Result<Vec<(Value, Option<String>)>, Stale> {
        #[derive(serde::Deserialize)]
        struct By {
            entrypoint: Option<String>,
        }
        if picked.is_empty() {
            return Ok(vec![]);
        }
        self.0.build_with(picked, |line| {
            let by = serde_json::from_str::<By>(line).ok();
            by.and_then(|by| by.entrypoint)
        })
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
        let all = self.build_with(items, |_| ())?;
        Ok(all.into_iter().map(|(m, ())| m).collect())
    }

    /// Each with what `f` makes of its line.
    fn build_with<T: Send>(
        &self,
        items: &[usize],
        f: impl Fn(&str) -> T + Sync,
    ) -> Result<Vec<(Value, T)>, Stale> {
        let runs = self.par_runs(items, |run| {
            let mut scratch = Vec::new();
            run.iter()
                .map(|&i| self.message_with(i, &mut scratch, &f))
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
        Ok(self.message_with(i, scratch, |_| ())?.0)
    }

    fn message_with<T>(
        &self,
        i: usize,
        scratch: &mut Vec<u8>,
        f: impl FnOnce(&str) -> T,
    ) -> Result<(Value, T), Stale> {
        let item = self.planned.plan.items[i];
        let bytes = match &self.lines {
            Lines::Buffer(b) => &b[item.start..item.start + item.len],
            Lines::File(f) => {
                scratch.resize(item.len, 0);
                read_at(f, scratch, item.start as u64).map_err(|_| Stale::Wrong)?;
                crate::read_meter::note(&self.path, |r| r.bytes += item.len as u64);
                &scratch[..]
            }
        };
        crate::read_meter::note(&self.path, |r| r.built += 1);
        let line = decode(bytes);
        let message = self.planned.plan.message(i, &line).ok_or(Stale::Wrong)?;
        Ok((message, f(&line)))
    }

    /// A cached plan's file still is what the plan was made from.
    fn still_same(&self) -> Result<(), Stale> {
        match &self.lines {
            Lines::Buffer(_) => Ok(()),
            Lines::File(f) => match f.metadata().ok().as_ref().and_then(FileKey::of) {
                Some(k) if k == self.planned.key || self.only_grew(f, k) => Ok(()),
                _ => Err(Stale::Moved),
            },
        }
    }

    /// For a live chat, which hears of the new lines by itself.
    fn only_grew(&self, f: &File, now: FileKey) -> bool {
        let Some(guard) = self.planned.guard.as_ref() else {
            return false;
        };
        let key = self.planned.key;
        let mut bytes = vec![0; guard.bytes.len()];
        self.ask.grow_from.is_some()
            && (now.dev, now.ino) == (key.dev, key.ino)
            && now.size > key.size
            && read_at(f, &mut bytes, guard.start()).is_ok()
            && *bytes == *guard.bytes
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
fn plan_cold(path: &Path, mut file: File, ask: Ask) -> io::Result<Snapshot> {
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
    // `<session id>.jsonl`
    let id = path.file_stem().unwrap_or_default().to_string_lossy();
    let (plan, facts, parsed) = transcript_index::plan_parsed(&buf, ask.facts.then_some(&*id));
    let plan = Arc::new(plan);
    let size = buf.len() as u64;
    let key = FileKey::of(&before);
    let after = file.metadata().ok().as_ref().and_then(FileKey::of);
    let grown = ask.grow_from.is_some_and(|from| cfg!(unix) && size >= from);
    let kept = key.zip(after).filter(|_| grown);
    let growing = kept.and_then(|(before, after)| {
        let upto = transcript_index::whole_lines(&buf);
        Some(Growing {
            key: read_as(before, after, size)?,
            guard: Guard::of(&buf, 0, upto as u64),
            parsed,
            plan: (upto == buf.len()).then(|| plan.clone()),
        })
    });
    let planned = Arc::new(Planned {
        key: key.unwrap_or(FileKey {
            dev: 0,
            ino: 0,
            size: 0,
            mtime: (0, 0),
            ctime: (0, 0),
        }),
        plan,
        guard: growing.as_ref().map(|g| g.guard.clone()),
        facts: facts.map(Arc::new),
        no_system: OnceLock::new(),
    });
    let mut c = cache();
    if let Some(growing) = growing {
        c.keep_growing(path, growing, GROWING_BUDGET);
    } else {
        c.take_growing(path);
    }
    if key.is_some_and(|key| size == key.size && after == Some(key)) {
        c.insert(path, planned.clone());
    }
    drop(c);
    Ok(Snapshot {
        planned,
        lines: Lines::Buffer(buf),
        ask,
        path: path.to_owned(),
    })
}

/// The snapshot of `path` to answer from: the cached plan when the file is
/// unchanged (and has the facts, if wanted), the plan grown by what was
/// appended, else a cold load. `fresh` always loads.
fn snapshot(path: &Path, fresh: bool, ask: Ask) -> io::Result<Snapshot> {
    let file = File::open(path)?;
    let key = FileKey::of(&file.metadata()?);
    let Some(key) = key else {
        return plan_cold(path, file, ask);
    };
    let of_file = |planned, file| Snapshot {
        ask,
        planned,
        lines: Lines::File(file),
        path: path.to_owned(),
    };
    let cached = |file: File| -> Result<Snapshot, File> {
        match cache().get(path, key) {
            Some(planned) if !fresh && (!ask.facts || planned.facts.is_some()) => {
                Ok(of_file(planned, file))
            }
            _ => Err(file),
        }
    };
    let grown = |file: File| -> Result<Snapshot, File> {
        // A plan grown has no facts.
        if fresh || ask.facts {
            return Err(file);
        }
        // Taken out: a read that fails or panics leaves none.
        let Some(growing) = cache().take_growing(path) else {
            return Err(file);
        };
        let Some((growing, planned)) = growing.read(path, &file) else {
            return Err(file);
        };
        let planned = Arc::new(planned);
        let mut c = cache();
        c.keep_growing(path, growing, GROWING_BUDGET);
        c.insert(path, planned.clone());
        drop(c);
        Ok(of_file(planned, file))
    };
    let file = match cached(file) {
        Ok(s) => return Ok(s),
        Err(f) => f,
    };
    // One cold load per file at a time; the others then hit the cache.
    let lock = cache().building.entry(path.to_owned()).or_default().clone();
    let building = lock.lock().unwrap_or_else(|e| e.into_inner());
    let out = match cached(file).or_else(grown) {
        Ok(s) => Ok(s),
        Err(file) => plan_cold(path, file, ask),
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
    ask: Ask,
    mut f: impl FnMut(&Snapshot) -> Result<T, Stale>,
) -> io::Result<T> {
    let mut stale = match f(&snapshot(path, false, ask)?) {
        Ok(v) => return Ok(v),
        Err(stale) => stale,
    };
    if matches!(stale, Stale::Moved) && cache().growing.iter().any(|(p, _)| p == path) {
        // A page asked for while the chat writes: read what it wrote.
        match f(&snapshot(path, false, ask)?) {
            Ok(v) => return Ok(v),
            Err(again) => stale = again,
        }
    }
    let mut c = cache();
    c.remove(path);
    if matches!(stale, Stale::Wrong) {
        c.take_growing(path);
    }
    drop(c);
    f(&snapshot(path, true, ask)?).map_err(|_| io::Error::other("transcript changed while read"))
}

/// What a chat's start asks of its transcript besides the messages, or `None`
/// when it can't be read. One pass answers for all of them, and for the
/// replay, as long as the file stays as it is.
pub(crate) fn facts(path: &Path) -> Option<Arc<Facts>> {
    let ask = Ask {
        facts: true,
        grow_from: Some(GROW_FROM),
    };
    snapshot(path, false, ask).ok()?.planned.facts.clone()
}

/// Forget what is kept to grow session `id`'s plan: the chat has ended.
pub(crate) fn forget(id: &str) {
    let growing = &mut cache().growing;
    growing.retain(|(p, _)| p.file_stem().is_none_or(|stem| stem != id));
}

/// `f` over the messages of `path`, from the cached plan when the file is
/// unchanged, or grown by what was appended. It runs again when the file changed meanwhile, so it only
/// collects; what it returns is acted on afterwards.
pub(crate) fn live<T>(
    path: &Path,
    facts: bool,
    mut f: impl FnMut(&Live<'_>) -> Result<T, Stale>,
) -> io::Result<T> {
    let ask = Ask {
        facts,
        grow_from: Some(GROW_FROM),
    };
    with_snapshot(path, ask, |s| f(&Live(s)))
}

/// `getSessionMessages` over `path`: the messages, or `Err` where the SDK's
/// read fails (callers answer `[]`).
pub fn values(path: &Path, include_system: bool) -> io::Result<Vec<Value>> {
    with_snapshot(path, Ask::default(), |s| s.values(include_system))
}

/// [`values`] as `JSON.stringify` writes the array's items (`,`-joined,
/// without the brackets), appended to `out`.
pub fn write_all(path: &Path, include_system: bool, out: &mut String) -> io::Result<()> {
    let at = out.len();
    with_snapshot(path, Ask::default(), |s| {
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
    with_snapshot(path, Ask::default(), |s| {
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
    c.growing.clear();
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
                plan: wrong.into(),
                facts: None,
                guard: None,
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
        let snap = snapshot(&path, false, Ask::default()).unwrap();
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
            snapshot(&path, false, Ask::default()).unwrap().lines,
            Lines::File(_)
        ));
        assert!(matches!(
            snapshot(&path, true, Ask::default()).unwrap().lines,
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
            plan: transcript_index::plan(text.as_bytes()).into(),
            facts: None,
            guard: None,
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
            plan: plan.into(),
            facts: None,
            guard: None,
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
                plan: huge.into(),
                facts: None,
                guard: None,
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

    const LIVE: Ask = Ask {
        facts: false,
        grow_from: Some(0),
    };

    /// What a live chat gets of `path`: the messages, from a plan checked
    /// against one made of the whole file.
    fn live_agrees(path: &Path, what: &str) -> Vec<Value> {
        let got = with_snapshot(path, LIVE, |s| {
            let whole = transcript_index::plan(&std::fs::read(path).unwrap());
            let plan = &s.planned.plan;
            assert_eq!(plan.items.len(), whole.items.len(), "{what}");
            for i in 0..whole.items.len() {
                let (a, b) = (&plan.items[i], &whole.items[i]);
                assert_eq!(format!("{a:?}"), format!("{b:?}"), "{what}: {i}");
                assert_eq!(plan.uuid(i), whole.uuid(i), "{what}: {i}");
            }
            s.values(true)
        });
        got.unwrap()
    }

    fn append(path: &Path, bytes: &[u8]) {
        let mut f = std::fs::File::options().append(true).open(path).unwrap();
        std::io::Write::write_all(&mut f, bytes).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_grown_plan_is_the_whole_files_plan() {
        use crate::transcript_index::tests::synth;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        let mut rng = synth::Rng::new(21);
        let (mut steps, mut appends) = (0, 0);
        for seed in 0..1200u64 {
            let all = if seed % 2 == 0 {
                synth::chaos(seed)
            } else {
                synth::chain_ends(seed)
            };
            let other = synth::chaos(seed + 50_000);
            std::fs::write(&path, b"").unwrap();
            live_agrees(&path, "empty");
            let mut at = 0;
            while at < all.len() {
                let more = 1 + rng.below(all.len() / 6 + 1);
                let next = &all[at..(at + more).min(all.len())];
                at += next.len();
                append(&path, next);
                appends += 1;
                let what = format!("seed {seed} at {at}");
                let got = live_agrees(&path, &what);
                steps += 1;
                if rng.chance(0.1) {
                    let text = std::fs::read(&path).unwrap();
                    let text = String::from_utf8_lossy(&text).into_owned();
                    let want = crate::transcript::reference_session_messages(&text, true);
                    assert_eq!(got, want, "{what}");
                }
                if !rng.chance(0.08) {
                    continue;
                }
                // Something else than an append happens to it.
                let mut now = std::fs::read(&path).unwrap();
                let kind = rng.below(7);
                match kind {
                    0 => now.truncate(rng.below(now.len())),
                    // Cut, then longer than it was.
                    1 => {
                        let size = now.len();
                        now.truncate(rng.below(size));
                        while now.len() <= size {
                            now.push(b'\n');
                            now.extend_from_slice(&other);
                        }
                    }
                    // Other bytes, the same size.
                    2 => {
                        let i = rng.below(now.len());
                        now[i] = if now[i] == b'x' { b'y' } else { b'x' };
                    }
                    // Its last lines gone.
                    3 => {
                        for _ in 0..=rng.below(3) {
                            let line = now[..now.len().saturating_sub(1)].iter();
                            now.truncate(
                                line.clone().rposition(|&b| b == b'\n').map_or(0, |i| i + 1),
                            );
                        }
                    }
                    // A longer line in the middle.
                    4 => {
                        let i = rng.below(now.len());
                        now.splice(i..i, other.iter().copied().take(300));
                    }
                    _ => {}
                }
                if kind == 5 {
                    let new = tmp.path().join("new");
                    now.extend_from_slice(b"\n");
                    now.extend_from_slice(&other);
                    std::fs::write(&new, &now).unwrap();
                    std::fs::rename(&new, &path).unwrap();
                } else {
                    std::fs::write(&path, &now).unwrap();
                }
                live_agrees(&path, &format!("{what}, change {kind}"));
                steps += 1;
            }
        }
        // Nearly every append was read alone.
        let whole = colds(&path);
        assert!(whole < steps - appends * 8 / 10, "{whole} of {steps}");
    }

    #[cfg(unix)]
    #[test]
    fn what_ends_growing() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("one-chat.jsonl");
        let more = |i: usize| line(&format!("z{i}"), None, "user", "more") + "\n";
        // A first line longer than the guard.
        let long = line("long", None, "user", &"x".repeat(3 * GUARD)) + "\n";
        std::fs::write(&path, &long).unwrap();
        live_agrees(&path, "first");
        assert_eq!(colds(&path), 1);
        append(&path, more(1).as_bytes());
        live_agrees(&path, "grown");
        assert_eq!(colds(&path), 1);
        // A page takes what a live chat has read, and never starts it.
        append(&path, more(2).as_bytes());
        full(&path);
        assert_eq!(colds(&path), 1);
        // The chat ends.
        forget("another-chat");
        append(&path, more(3).as_bytes());
        live_agrees(&path, "another ended");
        assert_eq!(colds(&path), 1);
        forget("one-chat");
        append(&path, more(4).as_bytes());
        full(&path);
        append(&path, more(5).as_bytes());
        full(&path);
        assert_eq!(colds(&path), 3);
        // Too small to keep.
        let ask = Ask {
            grow_from: Some(1 << 20),
            ..LIVE
        };
        snapshot(&path, true, ask).unwrap();
        append(&path, more(6).as_bytes());
        snapshot(&path, false, ask).unwrap();
        assert_eq!(colds(&path), 5);
    }

    #[cfg(unix)]
    #[test]
    fn a_write_during_a_read_is_read_next_time() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        std::fs::write(&path, chain('h', 4)).unwrap();
        // During the whole read, then during one of new lines.
        for _ in 0..2 {
            *TOUCH.lock().unwrap() = Some(path.clone());
            snapshot(&path, false, LIVE).unwrap();
            assert!(TOUCH.lock().unwrap().is_none(), "touched");
            append(
                &path,
                (line("h901", Some("h900"), "user", "next") + "\n").as_bytes(),
            );
        }
        live_agrees(&path, "after");
        assert_eq!(colds(&path), 1);
        // And while messages are built from the plan: a live chat takes
        // them, a page doesn't.
        let live = snapshot(&path, false, LIVE).unwrap();
        let page = snapshot(&path, false, Ask::default()).unwrap();
        append(&path, b"{}\n");
        assert!(live.values(true).is_ok());
        assert!(matches!(page.values(true), Err(Stale::Moved)));
        // Not one that was rewritten.
        std::fs::write(&path, chain('i', 90)).unwrap();
        assert!(live.values(true).is_err());
    }

    /// The one change that goes unseen, which no writer here makes: bytes
    /// changed in place, the size kept, and an append before the next look at
    /// the file. A message is still built from its line as it is now, and one
    /// whose uuid isn't the planned one has the file read whole.
    #[cfg(unix)]
    #[test]
    fn a_message_edited_in_place_is_the_edited_one() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("edited.jsonl");
        let text = chain('j', 90);
        std::fs::write(&path, &text).unwrap();
        live_agrees(&path, "first");
        for (from, to, whole) in [("j says 0", "j spoke0", 1), ("\"j000\"", "\"j999\"", 2)] {
            let edited = std::fs::read_to_string(&path).unwrap().replace(from, to);
            std::fs::write(&path, edited).unwrap();
            append(&path, b"{}\n");
            let got = with_snapshot(&path, LIVE, |s| s.values(true)).unwrap();
            assert_eq!(got.len(), 90);
            assert!(got[0].to_string().contains(to), "{}", got[0]);
            assert_eq!(colds(&path), whole);
        }
    }

    #[test]
    fn what_is_kept_to_grow_is_bounded() {
        let growing = |lines: usize| {
            let text = chain('k', lines);
            let (plan, _, parsed) = transcript_index::plan_parsed(text.as_bytes(), None);
            Growing {
                key: planned(1).key,
                guard: Guard::of(text.as_bytes(), 0, text.len() as u64),
                parsed,
                plan: Some(plan.into()),
            }
        };
        let per = growing(50).heap_bytes();
        assert!(per > 50 * 300 && per < 50 * 1000, "{per}");
        let mut c = Cache::default();
        let budget = per * 3;
        for name in ["/a", "/b", "/c"] {
            c.keep_growing(Path::new(name), growing(50), budget);
        }
        // `/a` is read again, so `/b` goes first.
        let a = c.take_growing(Path::new("/a")).unwrap();
        c.keep_growing(Path::new("/a"), a, budget);
        c.keep_growing(Path::new("/d"), growing(50), budget);
        let kept = |c: &Cache| -> Vec<String> {
            let paths = c.growing.iter().map(|(p, _)| p.display().to_string());
            paths.collect()
        };
        assert_eq!(kept(&c), ["/c", "/a", "/d"]);
        // One that doesn't fit leaves the others alone.
        c.keep_growing(Path::new("/huge"), growing(400), budget);
        assert_eq!(kept(&c), ["/c", "/a", "/d"]);
    }
}
