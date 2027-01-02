//! [`Writes`]: the saves and actions under way, which a quit waits for
//! (GF725).
//!
//! A write is counted from the call, or from its `send`, until the head of
//! its answer is there. One per backend, never one per process: tests run
//! side by side.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// No write for this long in a row: a page's save may still be on its way
/// to its task.
const QUIET: Duration = Duration::from_millis(20);

#[derive(Default)]
struct Inner {
    running: Mutex<usize>,
    changed: Condvar,
}

/// Clones count together.
#[derive(Clone, Default)]
pub struct Writes(Arc<Inner>);

/// Counted until it is dropped.
pub struct Writing(Arc<Inner>);

impl Drop for Writing {
    fn drop(&mut self) {
        *self
            .0
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.changed.notify_all();
    }
}

impl Writes {
    /// Counts the request if a quit waits for its kind.
    pub fn begin(&self, method: &str, url: &str) -> Option<Writing> {
        waits_at_quit(method, url).then(|| {
            *self
                .0
                .running
                .lock()
                .unwrap_or_else(PoisonError::into_inner) += 1;
            self.0.changed.notify_all();
            Writing(self.0.clone())
        })
    }

    /// Blocks until none has run for 20 ms, or until `end`. How many are
    /// left.
    pub fn wait(&self, end: Instant) -> usize {
        let mut n = self
            .0
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return *n;
            }
            let idle = *n == 0;
            let wait = if idle { QUIET.min(left) } else { left };
            let (next, out) = self
                .0
                .changed
                .wait_timeout(n, wait)
                .unwrap_or_else(PoisonError::into_inner);
            n = next;
            if idle && *n == 0 && out.timed_out() {
                return 0;
            }
        }
    }
}

/// Whether a quit waits for this request: every write but those that only
/// act on what the quit ends anyway, a helper run, or something long that
/// repeats by itself. A prompt (`input`) has its own way out: what the
/// server didn't take goes to the draft (`lanes.rs`).
pub fn waits_at_quit(method: &str, url: &str) -> bool {
    if ["GET", "HEAD", "OPTIONS"]
        .iter()
        .any(|m| method.eq_ignore_ascii_case(m))
    {
        return false;
    }
    let path = url.split(['?', '#']).next().unwrap_or(url);
    // `http://host/api/…` too.
    let path = path.find("/api/").map_or(path, |at| &path[at + 5..]);
    let parts: Vec<&str> = path.split('/').collect();
    if let ["customizations", _, "description"] = parts[..] {
        // POST has Claude write one.
        return !method.eq_ignore_ascii_case("POST");
    }
    !matches!(
        parts[..],
        ["sessions"]
            | [
                "sessions",
                _,
                "input"
                    | "bash"
                    | "recap"
                    | "interrupt"
                    | "permission"
                    | "ask-answer"
                    | "elicitation"
                    | "ultracode"
                    | "fast"
                    | "advisor"
                    | "background-task"
                    | "stop-task"
                    | "mcp-dynamic"
                    | "holder"
            ]
            | ["voice", ..]
            | ["mcp", _, "reconnect"]
            | ["workspaces", _, "shell" | "reveal"]
            | ["workspaces", _, "git", "commit-message"]
            | [
                "customizations",
                _,
                "auto-fix" | "preview" | "build-app",
                ..
            ]
            | ["updater", "apply" | "check"]
            | ["cost", "refresh-prices"]
            | ["schedule", _, "run-now"]
            | ["heapdump"]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quit_waits_for_saves_and_not_for_what_it_ends() {
        for (m, u) in [
            ("PUT", "/api/settings/full?scope=user"),
            ("patch", "/api/workspaces/w"),
            ("POST", "/api/workspaces/w/move-sessions"),
            ("POST", "/api/workspaces/w/git/commit"),
            ("PUT", "/api/workspaces/w/files"),
            ("POST", "/api/settings/import"),
            ("POST", "/api/sessions/rename"),
            ("POST", "/api/sessions/s/mode"),
            ("PUT", "/api/sessions/s/prompt-draft"),
            ("DELETE", "/api/sessions/s/queue/q"),
            ("PATCH", "/api/customizations/c/description"),
            ("POST", "http://127.0.0.1:3100/api/hooks"),
        ] {
            assert!(waits_at_quit(m, u), "{m} {u}");
        }
        for (m, u) in [
            ("GET", "/api/settings/full"),
            ("POST", "/api/sessions"),
            ("POST", "/api/sessions/s/bash"),
            ("POST", "/api/sessions/s/input?x=1"),
            ("POST", "/api/workspaces/w/git/commit-message"),
            ("POST", "/api/customizations/c/preview/restart"),
            ("POST", "/api/customizations/c/description"),
            ("POST", "http://127.0.0.1:3100/api/sessions/s/fast"),
        ] {
            assert!(!waits_at_quit(m, u), "{m} {u}");
        }
    }

    /// A save nobody waits for any more is waited for all the same, over
    /// both transports; a `!` command isn't.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_running_save_is_finished_first() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use crate::{InProcessTransport, RemoteTransport, Request, Transport};

        let saved = Arc::new(AtomicUsize::new(0));
        let n = saved.clone();
        let save = move || async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            n.fetch_add(1, Ordering::SeqCst);
            "{}"
        };
        let stuck = || std::future::pending::<&str>();
        let router = axum::Router::new()
            .route("/api/hooks", axum::routing::put(save))
            .route("/api/sessions/s/bash", axum::routing::post(stuck));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let served = router.clone();
        tokio::spawn(async move { axum::serve(listener, served).await });
        let writes = Writes::default();
        let here = InProcessTransport::from_router(router).with_writes(writes.clone());
        let there = RemoteTransport::new(&origin)
            .unwrap()
            .with_writes(writes.clone());
        for t in [here.shared(), there.shared()] {
            let (bash, before) = (t.clone(), saved.load(Ordering::SeqCst));
            let bash = tokio::spawn(async move {
                let _ = bash.send(Request::post("/api/sessions/s/bash")).await;
            });
            drop(tokio::spawn(async move {
                let _ = t.send(Request::new("PUT", "/api/hooks")).await;
            }));
            tokio::time::sleep(Duration::from_millis(50)).await;
            let w = writes.clone();
            let end = Instant::now() + Duration::from_secs(20);
            let left = tokio::task::spawn_blocking(move || w.wait(end)).await;
            assert_eq!(left.unwrap(), 0);
            assert_eq!(saved.load(Ordering::SeqCst), before + 1);
            bash.abort();
        }
    }

    #[test]
    fn the_wait_ends_with_the_last_write_or_at_its_limit() {
        let writes = Writes::default();
        let soon = || Instant::now() + Duration::from_secs(30);
        let t0 = Instant::now();
        assert_eq!(writes.wait(soon()), 0);
        let one = writes.begin("PUT", "/api/hooks").unwrap();
        assert!(writes.begin("GET", "/api/hooks").is_none());
        assert_eq!(writes.wait(Instant::now() + Duration::from_millis(30)), 1);
        let ends = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            drop(one);
        });
        assert_eq!(writes.wait(soon()), 0);
        ends.join().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(20));
    }
}
