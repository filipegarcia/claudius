//! Asking a folder that may not answer: a network share that hangs, or a
//! disk that is still spinning up.
//!
//! A system call on such a folder blocks its thread, and nothing can call it
//! back. So before a workspace's folder is used or a process is started in
//! it, [`ask`] (or [`ask_async`]) looks at it on a thread of its own, at
//! most one per folder, and the caller stops waiting after a limit. Rust
//! only: Node asks on libuv's threads and waits for as long as it takes.

use std::collections::HashMap;
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long whoever needs a folder waits for it: long enough for a sleeping
/// disk to spin up.
pub const ANSWER: Duration = Duration::from_secs(30);

/// How long a request waits for folders it may turn out not to need: other
/// registered folders, asked for their real path. Until one answers, only
/// that second spelling and its worktrees aren't known.
pub const ALIAS: Duration = Duration::from_secs(5);

/// How long a start waits for another workspace's folder, only to learn
/// whether it is its own under a second spelling.
const GLANCE: Duration = Duration::from_secs(1);

/// `stat` of `path`, or `ETIMEDOUT` when it doesn't answer within `limit`.
/// It blocks its thread that long: [`ask_async`] in async code.
pub fn ask(path: &Path, limit: Duration) -> io::Result<Metadata> {
    ASKER.begin(path, STAT)?.stat(limit_for(path, limit))
}

/// [`ask`], waiting on tokio's blocking pool. (A tokio timer instead would
/// run out at once under a paused test clock.)
pub async fn ask_async(path: PathBuf, limit: Duration) -> io::Result<Metadata> {
    tokio::task::spawn_blocking(move || ask(&path, limit))
        .await
        .unwrap_or_else(|e| Err(io::Error::other(e)))
}

/// Before a process is started in `cwd`, as `spawn()` returns only once the
/// child has entered it: an error when the folder doesn't answer within
/// `limit`. Any other fault is the spawn's own to report.
pub async fn ready_for_spawn(cwd: &Path, limit: Duration) -> io::Result<()> {
    match ask_async(cwd.to_owned(), limit).await {
        Err(e) if is_silent(&e) => Err(e),
        _ => Ok(()),
    }
}

/// `realpath` of each folder, in their order; `ETIMEDOUT` for one that
/// doesn't answer within `limit`. They are asked eight at a time, so one
/// that is silent doesn't use up the others' time.
pub fn real_paths(paths: &[String], limit: Duration) -> Vec<io::Result<PathBuf>> {
    real_paths_by(paths, |p| limit_for(p, limit))
}

/// [`real_paths`] for folders a start can do without: each has [`GLANCE`].
pub fn real_paths_at_a_glance(paths: &[String]) -> Vec<io::Result<PathBuf>> {
    real_paths_by(paths, |_| GLANCE)
}

fn real_paths_by(paths: &[String], limit: impl Fn(&Path) -> Duration) -> Vec<io::Result<PathBuf>> {
    let mut out = Vec::with_capacity(paths.len());
    for some in paths.chunks(8) {
        let asked: Vec<_> = some.iter().map(|p| ASKER.begin(p.as_ref(), REAL)).collect();
        for (path, ticket) in some.iter().zip(asked) {
            out.push(ticket.and_then(|t| t.real(limit(path.as_ref()))));
        }
    }
    out
}

/// The error of a folder that didn't answer in time.
pub fn silent_error() -> io::Error {
    io::Error::from_raw_os_error(TIMED_OUT)
}

/// Whether `e` is [`silent_error`]'s.
pub fn is_silent(e: &io::Error) -> bool {
    e.raw_os_error() == Some(TIMED_OUT)
}

#[cfg(unix)]
const TIMED_OUT: i32 = libc::ETIMEDOUT;
/// `WSAETIMEDOUT`
#[cfg(not(unix))]
const TIMED_OUT: i32 = 10060;

/// What to find out about a folder.
#[derive(Clone, Copy)]
struct Want {
    stat: bool,
    real: bool,
}

const STAT: Want = Want {
    stat: true,
    real: false,
};
const REAL: Want = Want {
    stat: false,
    real: true,
};

type Probe<T> = Box<dyn Fn(&Path) -> io::Result<T> + Send + Sync>;

/// The questions under way, one thread per folder.
struct Asker {
    stat: Probe<Metadata>,
    real: Probe<PathBuf>,
    open: Mutex<HashMap<PathBuf, Arc<Slot>>>,
}

static ASKER: LazyLock<Arc<Asker>> = LazyLock::new(|| {
    Asker::new(
        Box::new(|p| {
            test_hang(p);
            std::fs::metadata(p)
        }),
        Box::new(|p| {
            test_hang(p);
            std::fs::canonicalize(p)
        }),
    )
});

/// One folder's questions, asked in rounds.
struct Slot {
    state: Mutex<State>,
    answered: Condvar,
}

struct State {
    round: u64,
    since: Instant,
    /// Asked for while this round was under way. It may have looked at the
    /// folder before they came (one just created would read as missing), so
    /// they get the next round, all the same one.
    next: Option<Want>,
    /// The last answers, with their rounds.
    stat: Option<(u64, io::Result<Metadata>)>,
    real: Option<(u64, io::Result<PathBuf>)>,
}

impl Asker {
    fn new(stat: Probe<Metadata>, real: Probe<PathBuf>) -> Arc<Asker> {
        Arc::new(Asker {
            stat,
            real,
            open: Mutex::default(),
        })
    }

    /// Put a question to `path`: to a new thread, or to the one that is
    /// already asking it.
    fn begin(self: &Arc<Self>, path: &Path, want: Want) -> io::Result<Ticket> {
        let asked = Instant::now();
        let mut open = lock(&self.open);
        if let Some(slot) = open.get(path) {
            let mut st = lock(&slot.state);
            let next = st.next.get_or_insert(want);
            next.stat |= want.stat;
            next.real |= want.real;
            return Ok(Ticket {
                slot: slot.clone(),
                round: st.round + 1,
                asked,
            });
        }
        let slot = Arc::new(Slot {
            state: Mutex::new(State {
                round: 1,
                since: asked,
                next: None,
                stat: None,
                real: None,
            }),
            answered: Condvar::new(),
        });
        let (me, theirs, folder) = (self.clone(), slot.clone(), path.to_owned());
        std::thread::Builder::new()
            .name("ask-folder".into())
            .spawn(move || me.run(&folder, &theirs, want))?;
        open.insert(path.to_owned(), slot.clone());
        Ok(Ticket {
            slot,
            round: 1,
            asked,
        })
    }

    /// The folder's thread: a round, then the next while anyone asked for it.
    fn run(&self, path: &Path, slot: &Slot, mut want: Want) {
        loop {
            let stat = want.stat.then(|| (self.stat)(path));
            let real = want.real.then(|| (self.real)(path));
            // Under both locks, so nobody joins a thread that is ending.
            let mut open = lock(&self.open);
            let mut st = lock(&slot.state);
            let round = st.round;
            if let Some(r) = stat {
                st.stat = Some((round, r));
            }
            if let Some(r) = real {
                st.real = Some((round, r));
            }
            slot.answered.notify_all();
            match st.next.take() {
                Some(next) => {
                    st.round += 1;
                    st.since = Instant::now();
                    want = next;
                }
                None => {
                    open.remove(path);
                    return;
                }
            }
        }
    }
}

/// A question that was put, to be waited for.
struct Ticket {
    slot: Arc<Slot>,
    /// The first round that began after the question.
    round: u64,
    asked: Instant,
}

impl Ticket {
    fn stat(&self, limit: Duration) -> io::Result<Metadata> {
        self.wait(limit, |st| st.stat.as_ref())
    }

    fn real(&self, limit: Duration) -> io::Result<PathBuf> {
        self.wait(limit, |st| st.real.as_ref())
    }

    /// The answer, at most `limit` after the question. Not even that when
    /// the folder already owes one for longer.
    fn wait<T: Clone>(
        &self,
        limit: Duration,
        answer: impl Fn(&State) -> Option<&(u64, io::Result<T>)>,
    ) -> io::Result<T> {
        let mut st = lock(&self.slot.state);
        loop {
            if let Some((round, r)) = answer(&st)
                && *round >= self.round
            {
                return match r {
                    Ok(found) => Ok(found.clone()),
                    Err(e) => Err(copy_of(e)),
                };
            }
            let left = (self.asked.min(st.since) + limit).saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(silent_error());
            }
            st = self
                .slot
                .answered
                .wait_timeout(st, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

fn copy_of(e: &io::Error) -> io::Error {
    match e.raw_os_error() {
        Some(code) => io::Error::from_raw_os_error(code),
        None => io::Error::new(e.kind(), e.to_string()),
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `limit`, or the one a test set for the folders it holds.
#[cfg(debug_assertions)]
fn limit_for(path: &Path, limit: Duration) -> Duration {
    held(path)
        .and_then(|text| {
            let ms = text.lines().find_map(|l| l.strip_prefix("limit_ms="))?;
            ms.parse().ok().map(Duration::from_millis)
        })
        .unwrap_or(limit)
}

#[cfg(not(debug_assertions))]
fn limit_for(_path: &Path, limit: Duration) -> Duration {
    limit
}

/// Waits here while a test holds `path`, as a system call on a folder that
/// doesn't answer would. `CLAUDIUS_TEST_HANG` names a file that lists the
/// held folders, one a line; the file's removal lets every call go on. Each
/// call that has to wait adds its folder to `<that file>.asked`. Debug
/// builds only: a release build has no such switch.
#[doc(hidden)]
#[cfg(debug_assertions)]
pub fn test_hang(path: &Path) {
    if held(path).is_none() {
        return;
    }
    if let Some(file) = hang_file() {
        let mut log = file.clone().into_os_string();
        log.push(".asked");
        if let Ok(mut log) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
        {
            let _ = std::io::Write::write_all(&mut log, format!("{}\n", path.display()).as_bytes());
        }
    }
    while held(path).is_some() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[doc(hidden)]
#[cfg(not(debug_assertions))]
#[inline(always)]
pub fn test_hang(_path: &Path) {}

#[cfg(debug_assertions)]
fn hang_file() -> Option<&'static std::path::PathBuf> {
    static FILE: std::sync::LazyLock<Option<std::path::PathBuf>> =
        std::sync::LazyLock::new(|| std::env::var_os("CLAUDIUS_TEST_HANG").map(Into::into));
    FILE.as_ref()
}

/// What the test's file says while it lists `path`.
#[cfg(debug_assertions)]
fn held(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(hang_file()?).ok()?;
    text.lines().any(|l| Path::new(l) == path).then_some(text)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::mpsc::{Receiver, Sender, channel};

    use super::*;

    /// Far past what any of these waits takes, also on a loaded machine.
    const LONG: Duration = Duration::from_secs(60);
    const SHORT: Duration = Duration::from_millis(50);

    /// A folder whose `stat` answers when the test says so (or when the test
    /// ends, so no thread stays behind). Each round reports that it began.
    struct Fake {
        asker: Arc<Asker>,
        began: Receiver<()>,
        go: Sender<()>,
        rounds: Arc<AtomicUsize>,
    }

    fn fake() -> Fake {
        let (began_tx, began) = channel();
        let (go, wait) = channel::<()>();
        let wait = Mutex::new(wait);
        let rounds = Arc::new(AtomicUsize::new(0));
        let count = rounds.clone();
        let asker = Asker::new(
            Box::new(move |p| {
                count.fetch_add(1, SeqCst);
                let _ = began_tx.send(());
                let _ = lock(&wait).recv();
                std::fs::metadata(p)
            }),
            Box::new(|p| std::fs::canonicalize(p)),
        );
        Fake {
            asker,
            began,
            go,
            rounds,
        }
    }

    fn idle(asker: &Asker) {
        let end = Instant::now() + LONG;
        while !lock(&asker.open).is_empty() {
            assert!(Instant::now() < end, "a thread is still asking");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn answers_as_the_system_does() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "x").unwrap();
        assert!(ask(dir.path(), LONG).unwrap().is_dir());
        assert!(!ask(&file, LONG).unwrap().is_dir());
        let missing = dir.path().join("missing");
        let e = ask(&missing, LONG).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert_eq!(
            e.raw_os_error(),
            std::fs::metadata(&missing).unwrap_err().raw_os_error()
        );
        // An error without an OS code (a NUL in the path) keeps its kind.
        let e = ask(Path::new("a\0b"), LONG).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);

        let text = |p: &Path| p.to_str().unwrap().to_owned();
        let all: Vec<String> = (0..20)
            .map(|i| {
                let p = dir.path().join(format!("d{i}"));
                if i % 2 == 0 {
                    std::fs::create_dir(&p).unwrap();
                }
                text(&p)
            })
            .collect();
        let real = real_paths(&all, LONG);
        assert_eq!(real.len(), all.len());
        for (p, r) in all.iter().zip(real) {
            assert_eq!(r.ok(), std::fs::canonicalize(p).ok());
        }
    }

    #[test]
    fn many_callers_of_a_silent_folder_share_one_thread() {
        let f = fake();
        let dir = std::env::temp_dir();
        let first = f.asker.begin(&dir, STAT).unwrap();
        f.began.recv_timeout(LONG).unwrap();
        let tickets: Vec<Ticket> = (0..50)
            .map(|_| f.asker.begin(&dir, STAT).unwrap())
            .collect();
        assert!(is_silent(&first.stat(SHORT).unwrap_err()));
        for t in &tickets {
            assert!(is_silent(&t.stat(SHORT).unwrap_err()));
        }
        assert_eq!(f.rounds.load(SeqCst), 1);
        assert_eq!(lock(&f.asker.open).len(), 1);
        // Another folder isn't held up. (Its own thread, so only `begin`
        // is shared with the silent one.)
        let real = f.asker.begin(Path::new("/"), REAL).unwrap();
        assert_eq!(real.real(LONG).unwrap(), Path::new("/"));

        // It answers again: everyone who came meanwhile has one more round
        // between them.
        drop(f.go);
        for t in &tickets {
            assert!(t.stat(LONG).unwrap().is_dir());
        }
        idle(&f.asker);
        assert_eq!(f.rounds.load(SeqCst), 2);
        assert!(f.asker.begin(&dir, STAT).unwrap().stat(LONG).is_ok());
    }

    /// A folder that already owes an answer for longer than the limit isn't
    /// waited for again.
    #[test]
    fn a_folder_known_to_be_silent_is_not_waited_for() {
        let f = fake();
        let dir = std::env::temp_dir();
        let first = f.asker.begin(&dir, STAT).unwrap();
        f.began.recv_timeout(LONG).unwrap();
        let limit = Duration::from_millis(300);
        assert!(is_silent(&first.stat(limit).unwrap_err()));
        let later = f.asker.begin(&dir, STAT).unwrap();
        let asked = later.asked;
        assert!(is_silent(&later.stat(limit).unwrap_err()));
        // By its own deadline alone it would have waited until then.
        assert!(lock(&later.slot.state).since + limit <= asked);
    }

    /// A question put while an older one is open isn't answered by it.
    #[test]
    fn a_folder_made_after_an_open_question_is_found() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("new");
        let (began_tx, began) = channel();
        let (go, wait) = channel::<()>();
        let wait = Mutex::new(wait);
        let asker = Asker::new(
            Box::new(move |p| {
                let seen = std::fs::metadata(p);
                let _ = began_tx.send(());
                let _ = lock(&wait).recv();
                seen
            }),
            Box::new(|p| std::fs::canonicalize(p)),
        );
        let before = asker.begin(&dir, STAT).unwrap();
        began.recv_timeout(LONG).unwrap();
        std::fs::create_dir(&dir).unwrap();
        let after = asker.begin(&dir, STAT).unwrap();
        let real = asker.begin(&dir, REAL).unwrap();
        drop(go);
        // Its own answer, or the newer one if that is in already.
        let _ = before.stat(LONG);
        assert!(after.stat(LONG).unwrap().is_dir());
        assert_eq!(real.real(LONG).unwrap(), dir.canonicalize().unwrap());
        idle(&asker);
    }
}
