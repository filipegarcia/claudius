//! A microphone for tests and the offscreen shots (U07c3): no device is
//! ever opened. The test says what the "OS" answers (a capture, a refusal,
//! or nothing yet) and speaks chunks into the live capture.

use std::sync::{Arc, Mutex, MutexGuard};

use futures::channel::{mpsc, oneshot};

use super::voice::{AudioSource, Capture};
use crate::voice::CaptureError;

type Reply = oneshot::Sender<Result<Box<dyn Capture>, CaptureError>>;

/// An [`AudioSource`] the test drives. Clones share one microphone.
#[derive(Clone, Default)]
pub struct FakeAudio {
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    /// What the next start answers instead of a capture.
    refuse: Option<CaptureError>,
    /// Starts wait for [`FakeAudio::grant`] (the OS asking).
    hold: bool,
    held: Vec<(Reply, mpsc::UnboundedSender<Vec<u8>>)>,
    starts: usize,
    /// The capture handed over, while it isn't stopped: where chunks go.
    chunks: Option<mpsc::UnboundedSender<Vec<u8>>>,
    /// A capture is handed over and not yet dropped (the device held).
    live: bool,
    /// The live capture was stopped (`track.stop()`).
    stopped: bool,
}

impl FakeAudio {
    pub fn new() -> FakeAudio {
        FakeAudio::default()
    }

    /// Every start fails with `err` (a denied prompt, no device).
    pub fn refusing(err: CaptureError) -> FakeAudio {
        let f = FakeAudio::default();
        f.lock().refuse = Some(err);
        f
    }

    /// Starts wait for [`Self::grant`], as while the OS asks for the
    /// microphone.
    pub fn holding() -> FakeAudio {
        let f = FakeAudio::default();
        f.lock().hold = true;
        f
    }

    /// Answers the waiting starts with a capture. One whose receiver is
    /// gone (the session ended meanwhile) is dropped at once.
    pub fn grant(&self) {
        let held = std::mem::take(&mut self.lock().held);
        for (reply, chunks) in held {
            self.hand_over(reply, chunks);
        }
    }

    /// Delivers `chunk` from the live capture; false when no capture is
    /// live and running (nothing is delivered).
    pub fn speak(&self, chunk: &[u8]) -> bool {
        let g = self.lock();
        g.chunks
            .as_ref()
            .is_some_and(|tx| tx.unbounded_send(chunk.to_vec()).is_ok())
    }

    /// How many times the microphone was asked for.
    pub fn starts(&self) -> usize {
        self.lock().starts
    }

    /// A capture is held (handed over and not released).
    pub fn live(&self) -> bool {
        self.lock().live
    }

    /// The live capture was stopped.
    pub fn stopped(&self) -> bool {
        self.lock().stopped
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn hand_over(&self, reply: Reply, chunks: mpsc::UnboundedSender<Vec<u8>>) {
        {
            let mut g = self.lock();
            g.live = true;
            g.stopped = false;
            g.chunks = Some(chunks);
        }
        let capture: Box<dyn Capture> = Box::new(FakeCapture {
            inner: self.inner.clone(),
        });
        // A capture nobody takes is dropped here, which releases it.
        let _ = reply.send(Ok(capture));
    }
}

impl AudioSource for FakeAudio {
    fn start(
        &self,
        chunks: mpsc::UnboundedSender<Vec<u8>>,
    ) -> oneshot::Receiver<Result<Box<dyn Capture>, CaptureError>> {
        let (reply, rx) = oneshot::channel();
        let mut g = self.lock();
        g.starts += 1;
        if let Some(err) = g.refuse.clone() {
            drop(g);
            let _ = reply.send(Err(err));
        } else if g.hold {
            g.held.push((reply, chunks));
        } else {
            drop(g);
            self.hand_over(reply, chunks);
        }
        rx
    }
}

struct FakeCapture {
    inner: Arc<Mutex<Inner>>,
}

impl FakeCapture {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Capture for FakeCapture {
    fn stop(&mut self) {
        let mut g = self.lock();
        g.stopped = true;
        g.chunks = None;
    }
}

impl Drop for FakeCapture {
    fn drop(&mut self) {
        // Dropping releases the device, stopped or not.
        let mut g = self.lock();
        g.live = false;
        g.chunks = None;
    }
}
