//! Lines for stdout or stderr that can neither fail nor block their writer
//! (GF856).
//!
//! `println!` panics when stdout is gone (a closed terminal or pipe, a full
//! disk), and a pipe nobody reads blocks whoever prints, with every other
//! thread that prints after it waiting for std's lock. Node ignores such
//! errors. Here a thread of its own writes a queue: a line that can't be
//! written is lost, and the next one is tried again.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Past this much unwritten text, new lines are dropped and counted.
pub const MAX_BYTES: usize = 4 << 20;

/// See the module doc.
pub struct Lines {
    state: Mutex<State>,
    /// Something to write, or something written.
    changed: Condvar,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Vec<u8>>,
    /// What `queue` holds, and what is being written.
    bytes: usize,
    dropped: u64,
    writing: bool,
    /// No thread: nothing is ever written.
    dead: bool,
}

impl Lines {
    /// `sink` is used by the new thread only.
    pub fn start(name: &str, sink: impl Write + Send + 'static) -> Arc<Lines> {
        let lines = Arc::new(Lines {
            state: Mutex::default(),
            changed: Condvar::new(),
        });
        let me = lines.clone();
        let run = move || me.write_to(sink);
        if std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(run)
            .is_err()
        {
            lines.state().dead = true;
        }
        lines
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queue one line, its newline included.
    pub fn push(&self, line: &[u8]) {
        let mut st = self.state();
        if st.dead {
            return;
        }
        if st.bytes + line.len() > MAX_BYTES {
            st.dropped += 1;
            return;
        }
        st.bytes += line.len();
        st.queue.push_back(line.to_vec());
        drop(st);
        self.changed.notify_all();
    }

    /// Wait until everything is written or failed, at most `limit`. False
    /// when time ran out.
    pub fn flush(&self, limit: Duration) -> bool {
        let end = Instant::now() + limit;
        let mut st = self.state();
        while !st.dead && (st.writing || !st.queue.is_empty()) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            st = self
                .changed
                .wait_timeout(st, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    fn write_to(&self, mut sink: impl Write) {
        loop {
            let (batch, dropped) = {
                let mut st = self.state();
                while st.queue.is_empty() {
                    st = self
                        .changed
                        .wait(st)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                st.writing = true;
                (
                    std::mem::take(&mut st.queue),
                    std::mem::take(&mut st.dropped),
                )
            };
            for line in &batch {
                let _ = sink.write_all(line);
            }
            if dropped > 0 {
                let _ = writeln!(sink, "[claudius] {dropped} log lines were dropped");
            }
            let _ = sink.flush();
            let mut st = self.state();
            st.bytes -= batch.iter().map(Vec::len).sum::<usize>();
            st.writing = false;
            drop(st);
            self.changed.notify_all();
        }
    }
}

/// [`Lines::push`] as an `io::Write` that always succeeds; each `write` is
/// one line, waited for at most as long as the limit given.
pub struct LineWriter(pub Arc<Lines>, pub Option<Duration>);

impl Write for LineWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.push(buf);
        if let Some(limit) = self.1 {
            self.0.flush(limit);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    const LONG: Duration = Duration::from_secs(30);

    /// Each write waits for the test's go; what was written, in order.
    struct Gated {
        go: mpsc::Receiver<bool>,
        out: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for Gated {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if !self.go.recv().unwrap_or(true) {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.out.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn gated() -> (Arc<Lines>, mpsc::Sender<bool>, Arc<Mutex<Vec<u8>>>) {
        let (tx, go) = mpsc::channel();
        let out = Arc::new(Mutex::new(Vec::new()));
        let sink = Gated {
            go,
            out: out.clone(),
        };
        (Lines::start("test", sink), tx, out)
    }

    #[test]
    fn a_failed_write_loses_that_line_only() {
        let (lines, go, out) = gated();
        for l in ["one\n", "two\n", "three\n"] {
            lines.push(l.as_bytes());
        }
        for ok in [true, false, true] {
            go.send(ok).unwrap();
        }
        assert!(lines.flush(LONG));
        assert_eq!(*out.lock().unwrap(), b"one\nthree\n");
    }

    #[test]
    fn a_blocked_sink_blocks_nobody_and_the_gap_is_named() {
        let (lines, go, out) = gated();
        let line = [b'x'; 1024];
        for _ in 0..5 * 1024 {
            lines.push(&line);
        }
        assert!(lines.state().bytes <= MAX_BYTES);
        assert!(!lines.flush(Duration::from_millis(20)), "still blocked");
        // The sink works again.
        drop(go);
        assert!(lines.flush(LONG));
        lines.push(b"last\n");
        assert!(lines.flush(LONG));
        let out = String::from_utf8(out.lock().unwrap().clone()).unwrap();
        let kept = out.matches('x').count() / 1024;
        assert_eq!(kept, MAX_BYTES / 1024);
        // Said in one line, or in more when the writer got some in between.
        let dropped: usize = out
            .split("[claudius] ")
            .filter_map(|l| l.split_once(" log lines were dropped\n"))
            .filter_map(|(n, _)| n.parse::<usize>().ok())
            .sum();
        assert_eq!(dropped, 5 * 1024 - kept, "{}", &out[out.len() - 200..]);
        assert!(out.ends_with("last\n"));
    }
}
