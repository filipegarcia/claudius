//! The `claudius` binary's allocator: jemalloc, plus a purge once the server
//! goes quiet, so the memory a big request freed goes back to the OS (F04).
//!
//! macOS's system allocator keeps most of what a request frees. After the
//! perf harness's phase probe (`rust/scripts/perf/`) the server's RSS stayed
//! near 3 GB, 30 s later too. jemalloc gives dirty pages back on its
//! `dirty_decay_ms` clock, but that clock only moves on allocator calls, and
//! jemalloc has no background purge thread on macOS (its configure leaves it
//! out for Mach-O). A server that goes quiet after a big request would keep
//! the pages, so the router counts requests ([`track`]), and a task purges
//! every arena once no handler has run for [`QUIET`], or every [`MAX_BURST`]
//! of a stretch that never goes quiet ([`purge_when_quiet`]).
//! `rust/parity/perf.md` ("F04") has the measurements behind the choice.
//!
//! Only this binary (and its unit tests) sets the allocator. The library
//! crates stay allocator-agnostic, and their tests use the system one. On
//! Windows (MSVC, where jemalloc doesn't build) the binary keeps the system
//! allocator and the purge does nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use claudius_server::finish::Keep;
use tokio::sync::Notify;
use tokio::time::Instant;

#[cfg(not(target_env = "msvc"))]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// jemalloc's options, which it reads from `malloc_conf` at its first
/// allocation (`_rjem_` is the prefix tikv-jemalloc-sys builds it with).
/// While the server is busy, freed pages wait out jemalloc's default 10 s
/// so back-to-back big requests reuse them (a 1 s decay made the 107 MB
/// transcript loads 4-14% slower); the purge returns them once it's quiet.
/// They go straight back, with no lazy (`MADV_FREE`, "muzzy") stage: on
/// macOS a lazily freed page still counts as resident until the kernel
/// wants it. Both are jemalloc 5.3's defaults, pinned here because a jemalloc
/// update has changed them before (5.2 turned muzzy decay off).
#[cfg(not(target_env = "msvc"))]
#[unsafe(export_name = "_rjem_malloc_conf")]
static MALLOC_CONF: ConfStr = ConfStr(c"dirty_decay_ms:10000,muzzy_decay_ms:0".as_ptr());

/// A `const char *` jemalloc reads, as a `static`.
#[cfg(not(target_env = "msvc"))]
#[repr(transparent)]
struct ConfStr(*const std::ffi::c_char);
// SAFETY: it points at a string literal, which nothing writes.
#[cfg(not(target_env = "msvc"))]
unsafe impl Sync for ConfStr {}

/// How long no handler may have run before the purge.
pub const QUIET: Duration = Duration::from_secs(1);
/// A stretch with no quiet second in it still purges this often.
pub const MAX_BURST: Duration = Duration::from_secs(30);

/// Requests seen and handlers running, and the purge task's wake-up.
pub struct Activity {
    seq: AtomicU64,
    running: AtomicUsize,
    wake: Notify,
}

impl Activity {
    pub const fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            running: AtomicUsize::new(0),
            wake: Notify::const_new(),
        }
    }

    /// A handler starts; it ends when the guard drops.
    pub fn begin(&self) -> Running<'_> {
        self.running.fetch_add(1, Ordering::Relaxed);
        self.bump();
        Running(self)
    }

    fn bump(&self) {
        self.seq.fetch_add(1, Ordering::Relaxed);
        self.wake.notify_one();
    }
}

/// One running handler (see [`Activity::begin`]).
pub struct Running<'a>(&'a Activity);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::Relaxed);
        self.0.bump();
    }
}

/// The server's requests.
pub static ACTIVITY: Activity = Activity::new();

/// The router's outermost layer. A request counts until its handler has
/// answered: the body may still be streaming (an SSE stream counts only
/// until its head), but what the handler built and dropped is free by then.
///
/// A handler whose client left runs on ([`claudius_server::finish`]) after
/// this future is dropped: the count goes with it, so the purge comes after
/// what it frees.
pub async fn track(mut req: Request, next: Next) -> Response {
    let running = Arc::new(ACTIVITY.begin());
    req.extensions_mut().insert(Keep(running.clone()));
    let _running = running;
    next.run(req).await
}

/// Forever: wait for a request, then for [`QUIET`] with none running and
/// none new (or [`MAX_BURST`]), then `purge` on a blocking thread, once per
/// stretch of activity.
pub async fn purge_when_quiet(activity: &'static Activity, purge: fn()) {
    let mut purged_at = activity.seq.load(Ordering::Relaxed);
    loop {
        activity.wake.notified().await;
        let start = Instant::now();
        loop {
            let seen = activity.seq.load(Ordering::Relaxed);
            tokio::time::sleep(QUIET).await;
            let quiet = activity.running.load(Ordering::Relaxed) == 0
                && activity.seq.load(Ordering::Relaxed) == seen;
            if quiet || start.elapsed() >= MAX_BURST {
                break;
            }
        }
        // The wake-up a stretch's later requests left behind, with nothing
        // new since its purge.
        let seq = activity.seq.load(Ordering::Relaxed);
        if seq == purged_at {
            continue;
        }
        purged_at = seq;
        let _ = tokio::task::spawn_blocking(purge).await;
    }
}

/// Every arena's unused dirty pages back to the OS, now: `arena.4096.purge`,
/// 4096 being jemalloc's `MALLCTL_ARENAS_ALL`.
pub fn purge() {
    #[cfg(not(target_env = "msvc"))]
    // SAFETY: a void mallctl, with no old or new value.
    unsafe {
        tikv_jemalloc_sys::mallctl(
            c"arena.4096.purge".as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use tokio::time::sleep;

    use super::{Activity, MAX_BURST, QUIET, purge_when_quiet};

    /// jemalloc's `mallctl` reading a value of type `T`.
    #[cfg(not(target_env = "msvc"))]
    fn ctl_read<T: Default>(name: &std::ffi::CStr) -> T {
        let mut out = T::default();
        let mut len = size_of::<T>();
        // SAFETY: `out` and `len` describe a `T` the ctl writes.
        let rc = unsafe {
            tikv_jemalloc_sys::mallctl(
                name.as_ptr(),
                (&raw mut out).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(rc, 0, "{name:?}");
        out
    }

    /// Whether jemalloc owns `ptr` (`arenas.lookup`, which answers EINVAL
    /// for memory it didn't allocate).
    #[cfg(not(target_env = "msvc"))]
    fn jemalloc_owns(ptr: *const u8) -> bool {
        let mut arena = 0u32;
        let mut len = size_of::<u32>();
        let mut ptr = ptr.cast::<std::ffi::c_void>();
        // SAFETY: reads a `u32` arena index for the pointer it's given.
        unsafe {
            tikv_jemalloc_sys::mallctl(
                c"arenas.lookup".as_ptr(),
                (&raw mut arena).cast(),
                &mut len,
                (&raw mut ptr).cast(),
                size_of::<*const std::ffi::c_void>(),
            ) == 0
        }
    }

    #[cfg(not(target_env = "msvc"))]
    #[test]
    fn jemalloc_is_the_allocator_with_our_options() {
        let boxed = vec![1u8; 4096];
        assert!(jemalloc_owns(boxed.as_ptr()));
        // SAFETY: a plain malloc/free pair from the system allocator.
        unsafe {
            let system = libc::malloc(4096);
            assert!(!system.is_null());
            assert!(!jemalloc_owns(system.cast()));
            libc::free(system);
        }
        assert_eq!(ctl_read::<isize>(c"opt.dirty_decay_ms"), 10_000);
        assert_eq!(ctl_read::<isize>(c"opt.muzzy_decay_ms"), 0);
    }

    /// The process's resident memory as the OS charges it: macOS's
    /// `phys_footprint` (what Activity Monitor shows; compressed pages
    /// included), Linux's resident set.
    #[cfg(target_os = "macos")]
    fn resident() -> u64 {
        let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        // SAFETY: a v2 buffer for the v2 flavour, for this process.
        let rc = unsafe {
            libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V2, (&raw mut info).cast())
        };
        assert_eq!(rc, 0);
        info.ri_phys_footprint
    }
    #[cfg(target_os = "linux")]
    fn resident() -> u64 {
        let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
        let pages: u64 = statm.split(' ').nth(1).unwrap().parse().unwrap();
        // SAFETY: sysconf has no preconditions.
        pages * unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64
    }

    #[cfg(all(
        not(target_env = "msvc"),
        any(target_os = "macos", target_os = "linux")
    ))]
    #[test]
    fn purge_gives_freed_pages_back() {
        const MIB: u64 = 1 << 20;
        let before = resident();
        // 256 MiB written, so every page is resident, then freed: jemalloc
        // keeps the pages (its decay clock barely moved) until the purge.
        let chunks: Vec<Vec<u8>> = (0..4096)
            .map(|i| vec![(i % 255) as u8 + 1; 64 << 10])
            .collect();
        let held = resident();
        assert!(held >= before + 192 * MIB, "{before} -> {held}");
        drop(chunks);
        super::purge();
        let after = resident();
        assert!(
            after + 192 * MIB <= held,
            "held {held}, after the purge {after}"
        );
    }

    /// `purge_when_quiet` over a test's own counter, on the paused clock.
    macro_rules! counted {
        ($activity:ident, $purges:ident) => {
            static $activity: Activity = Activity::new();
            static $purges: AtomicUsize = AtomicUsize::new(0);
            fn count() {
                $purges.fetch_add(1, Ordering::Relaxed);
            }
            tokio::spawn(purge_when_quiet(&$activity, count));
        };
    }

    const MS: Duration = Duration::from_millis(1);

    #[tokio::test(start_paused = true)]
    async fn purges_once_after_a_quiet_second() {
        counted!(A, N);
        sleep(Duration::from_secs(60)).await;
        assert_eq!(N.load(Ordering::Relaxed), 0, "no request, no purge");
        drop(A.begin());
        sleep(QUIET - 10 * MS).await;
        assert_eq!(N.load(Ordering::Relaxed), 0, "not before a quiet second");
        sleep(20 * MS).await;
        assert_eq!(N.load(Ordering::Relaxed), 1);
        sleep(Duration::from_secs(60)).await;
        assert_eq!(N.load(Ordering::Relaxed), 1, "once per stretch");
        // The next request is a new stretch.
        drop(A.begin());
        sleep(QUIET + 10 * MS).await;
        assert_eq!(N.load(Ordering::Relaxed), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn waits_for_a_running_handler() {
        counted!(A, N);
        sleep(250 * MS).await;
        let running = A.begin();
        sleep(10 * QUIET + 500 * MS).await;
        assert_eq!(N.load(Ordering::Relaxed), 0, "a handler is still running");
        drop(running);
        // Its end starts the quiet second over.
        sleep(QUIET - 10 * MS).await;
        assert_eq!(N.load(Ordering::Relaxed), 0);
        sleep(QUIET + 20 * MS).await;
        assert_eq!(N.load(Ordering::Relaxed), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stretch_with_no_quiet_second_purges_every_max_burst() {
        counted!(A, N);
        sleep(250 * MS).await;
        // A request every half second: 30.5 s of them, then 34.5 s more.
        let requests = |n: usize| async move {
            for _ in 0..n {
                drop(A.begin());
                sleep(500 * MS).await;
            }
        };
        requests(61).await;
        assert_eq!(N.load(Ordering::Relaxed), 1, "at MAX_BURST");
        requests(69).await;
        assert_eq!(N.load(Ordering::Relaxed), 2, "at twice MAX_BURST");
        assert_eq!(MAX_BURST, 30 * QUIET);
        sleep(QUIET * 2 + 10 * MS).await;
        assert_eq!(N.load(Ordering::Relaxed), 3, "and once it goes quiet");
    }

    /// The router layer: a request runs from its arrival to its handler's
    /// answer, and each end is activity.
    #[tokio::test]
    async fn track_counts_a_request_until_its_handler_answers() {
        use axum::http::StatusCode;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        use super::{ACTIVITY, track};

        // A fallback, not a `.route`: `scripts/route-coverage.sh` reads the
        // crate's route paths, tests included.
        let app = axum::Router::new()
            .fallback(|| async {
                if ACTIVITY.running.load(Ordering::Relaxed) == 1 {
                    StatusCode::NO_CONTENT
                } else {
                    StatusCode::CONFLICT
                }
            })
            .layer(axum::middleware::from_fn(track));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        let seq = ACTIVITY.seq.load(Ordering::Relaxed);
        let mut conn = tokio::net::TcpStream::connect(addr).await.unwrap();
        conn.write_all(b"GET / HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut res = String::new();
        conn.read_to_string(&mut res).await.unwrap();
        assert!(res.starts_with("HTTP/1.1 204 "), "{res}");
        assert_eq!(ACTIVITY.running.load(Ordering::Relaxed), 0);
        assert_eq!(ACTIVITY.seq.load(Ordering::Relaxed), seq + 2);

        // A handler that runs on without its client counts until its end.
        let gate = Arc::new(tokio::sync::Notify::new());
        let opened = gate.clone();
        let app = axum::Router::new()
            .fallback(move || async move { opened.notified().await })
            .layer(axum::middleware::from_fn(claudius_server::finish::layer))
            .layer(axum::middleware::from_fn(track));
        let req = axum::http::Request::new(axum::body::Body::empty());
        let mut call = Box::pin(tower::ServiceExt::oneshot(app, req));
        assert!(futures::poll!(&mut call).is_pending());
        drop(call);
        sleep(Duration::from_millis(20)).await;
        assert_eq!(ACTIVITY.running.load(Ordering::Relaxed), 1);
        gate.notify_one();
        while ACTIVITY.running.load(Ordering::Relaxed) != 0 {
            sleep(Duration::from_millis(1)).await;
        }
    }
}
