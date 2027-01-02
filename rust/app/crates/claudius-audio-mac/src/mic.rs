//! The microphone's behaviour over a [`Backend`] (U07c3a), with no
//! `unsafe`: what `getUserMedia` and the recorder worklet do between the
//! mic click and the chunks (useVoice.ts:391-478).
//!
//! [`Mic::start`] asks the backend for the microphone's authorization, as
//! Chromium does before it opens the device: denied or restricted fails at
//! once with [`CaptureError::Denied`] (`NotAllowedError`, whose message the
//! mic's title shows); not determined asks the OS first (its prompt), and a
//! refusal there is the same error. Then the backend opens the input (off
//! the UI thread: voice processing takes a while to set up) and hands each
//! buffer of its first channel, Float32 at the hardware rate, to the tap,
//! which runs it through the worklet's [`Resampler`].
//!
//! The capture is handed over once the input is heard: the first buffer with
//! a sample that isn't exactly zero. Until then the chunks are held (and
//! sent first, so no first word is lost), and an input that gives nothing
//! but exact zeros for [`SILENCE_REFUSAL_SECS`] is a microphone nothing comes
//! from: a muted one, or one macOS gives only digital silence of, whatever
//! the authorization said. [`NO_SOUND`] names both (GF813). A real
//! microphone, even a quiet one through noise suppression, is never exactly
//! zero for long.
//!
//! [`Capture::stop`] is `track.stop()`: no more chunks (the chunk channel is
//! closed). Dropping the capture releases the device. An input that stops
//! on its own after the handover (unplugged, taken over: the track's
//! `ended`, CC 2.1.332) closes the channel too, which the composer reads as
//! the microphone ending. A capture nobody takes (the dictation ended while
//! the OS asked) is released.

#![deny(unsafe_code)]

use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::task::{Context, Wake, Waker};

use claudius_composer::view::{AudioSource, Capture};
use claudius_composer::voice::{CaptureError, Resampler};
use futures::channel::{mpsc, oneshot};

/// How long an input may give only exact zeros before the start fails with
/// [`NO_SOUND`].
pub const SILENCE_REFUSAL_SECS: f64 = 2.0;

/// The title for a microphone that is allowed and gives nothing.
pub const NO_SOUND: &str = "No sound from the microphone. Is it muted? If not, turn Claudius off and on again in System Settings, Privacy & Security, Microphone.";

/// Chromium's `NotReadableError` message when the audio device can't be
/// started (`err.message`, useVoice.ts:494).
pub const START_FAILED: &str = "Could not start audio source";

/// The OS's answer for the microphone (`AVAuthorizationStatus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authorization {
    /// Never asked: the OS prompts on the request.
    NotDetermined,
    /// Not allowed by a policy (parental controls, MDM).
    Restricted,
    /// The user said no (System Settings › Privacy › Microphone).
    Denied,
    Authorized,
}

/// The input's first channel, one buffer: Float32 samples and their rate.
/// Runs on the audio thread.
pub type Tap = Box<dyn FnMut(&[f32], f64) + Send>;

/// The input stopped on its own (it runs once, on any thread).
pub type Ended = Box<dyn FnOnce() + Send>;

/// The open's outcome: the running input, or why it couldn't start.
pub type Opened = Box<dyn FnOnce(Result<Box<dyn Engine>, CaptureError>) + Send>;

/// The OS side of the microphone.
pub trait Backend: Send + Sync + 'static {
    /// The microphone's authorization, without asking.
    fn authorization(&self) -> Authorization;

    /// Asks for the microphone (the OS prompts when it never asked); `done`
    /// gets whether it was granted, on any thread.
    fn request_access(&self, done: Box<dyn FnOnce(bool) + Send>);

    /// Opens the input with voice processing and taps it. Doesn't block:
    /// `opened` gets the running input or the error, on any thread; from
    /// then on `tap` gets each buffer, and `ended` runs if the input stops
    /// by itself.
    fn open(&self, tap: Tap, ended: Ended, opened: Opened);
}

/// A running input. Dropping it stops it and releases the device.
pub trait Engine: Send {}

/// The microphone over `B`.
pub struct Mic<B> {
    backend: Arc<B>,
}

impl<B: Backend> Mic<B> {
    pub fn new(backend: B) -> Self {
        Mic {
            backend: Arc::new(backend),
        }
    }
}

type Started = Result<Box<dyn Capture>, CaptureError>;
type Reply = oneshot::Sender<Started>;

/// Whether the input has been heard.
enum Heard {
    /// Not yet: the chunks so far and how many all-zero frames came.
    Pending {
        held: Vec<Vec<u8>>,
        silent: f64,
    },
    Yes,
    /// Only zeros for [`SILENCE_REFUSAL_SECS`].
    Silent,
}

/// One start's state, shared by the tap, the backend's callbacks and the
/// capture.
struct Feed {
    reply: Option<Reply>,
    chunks: Option<mpsc::UnboundedSender<Vec<u8>>>,
    /// The running input, from the open until the handover.
    engine: Option<Box<dyn Engine>>,
    opened: bool,
    heard: Heard,
    /// The worklet, for the rate it was made at.
    resampler: Option<(f64, Resampler)>,
    /// Stopped, refused, failed or released: nothing more goes out.
    done: bool,
}

/// What to do once the lock is let go: answering the start can drop a
/// capture (its receiver gone), whose drop takes the lock.
#[derive(Default)]
#[must_use]
struct After {
    reply: Option<(Reply, Started)>,
    release: Option<Box<dyn Engine>>,
}

impl After {
    fn run(self) {
        if let Some((reply, result)) = self.reply {
            // A capture nobody takes is dropped here, which releases it.
            let _ = reply.send(result);
        }
        drop(self.release);
    }
}

type Shared = Arc<Mutex<Feed>>;

fn lock(feed: &Shared) -> MutexGuard<'_, Feed> {
    feed.lock().unwrap_or_else(|e| e.into_inner())
}

impl Feed {
    fn new(reply: Reply, chunks: mpsc::UnboundedSender<Vec<u8>>) -> Shared {
        Arc::new(Mutex::new(Feed {
            reply: Some(reply),
            chunks: Some(chunks),
            engine: None,
            opened: false,
            heard: Heard::Pending {
                held: Vec::new(),
                silent: 0.0,
            },
            resampler: None,
            done: false,
        }))
    }

    /// Ends the start with `err` (no capture), releasing any input.
    fn fail(&mut self, err: CaptureError) -> After {
        self.done = true;
        self.chunks = None;
        After {
            reply: self.reply.take().map(|r| (r, Err(err))),
            release: self.engine.take(),
        }
    }

    /// Stops sending and gives back the input to release.
    fn finish(&mut self) -> After {
        self.done = true;
        self.chunks = None;
        After {
            reply: None,
            release: self.engine.take(),
        }
    }

    /// Hands the capture over once the input is open and heard, or refuses
    /// it once it was only silence.
    fn settle(&mut self, shared: &Shared) -> After {
        if self.done || !self.opened || self.reply.is_none() {
            return After::default();
        }
        match &mut self.heard {
            Heard::Pending { .. } => After::default(),
            Heard::Silent => self.fail(CaptureError::Failed(NO_SOUND.to_owned())),
            Heard::Yes => {
                let capture = MicCapture {
                    feed: shared.clone(),
                    engine: self.engine.take(),
                };
                After {
                    reply: self.reply.take().map(|r| (r, Ok(Box::new(capture) as _))),
                    release: None,
                }
            }
        }
    }

    /// One buffer from the input.
    fn tap(&mut self, shared: &Shared, samples: &[f32], rate: f64) -> After {
        if self.done {
            return After::default();
        }
        // The dictation ended while the OS asked or the input warmed up: no
        // live microphone for nothing.
        if self.reply.as_ref().is_some_and(|r| r.is_canceled()) {
            return self.finish();
        }
        if self.resampler.as_ref().is_none_or(|(r, _)| *r != rate) {
            self.resampler = Some((rate, Resampler::new(rate)));
        }
        let chunks = match &mut self.resampler {
            Some((_, resampler)) => resampler.process(samples),
            None => Vec::new(),
        };
        match &mut self.heard {
            Heard::Pending { held, silent } => {
                held.extend(chunks);
                if samples.iter().any(|s| *s != 0.0) {
                    let held = std::mem::take(held);
                    self.heard = Heard::Yes;
                    self.send(held);
                } else {
                    *silent += samples.len() as f64;
                    if *silent >= rate * SILENCE_REFUSAL_SECS {
                        self.heard = Heard::Silent;
                    }
                }
            }
            Heard::Yes => self.send(chunks),
            Heard::Silent => {}
        }
        self.settle(shared)
    }

    /// Queues `chunks` on the channel; the composer reads them once it holds
    /// the capture (the held ones first, in order).
    fn send(&mut self, chunks: Vec<Vec<u8>>) {
        if let Some(tx) = &self.chunks {
            for chunk in chunks {
                let _ = tx.unbounded_send(chunk);
            }
        }
    }
}

impl<B: Backend> AudioSource for Mic<B> {
    fn start(&self, chunks: mpsc::UnboundedSender<Vec<u8>>) -> oneshot::Receiver<Started> {
        let (reply, rx) = oneshot::channel();
        let feed = Feed::new(reply, chunks);
        match self.backend.authorization() {
            Authorization::Denied | Authorization::Restricted => {
                let after = lock(&feed).fail(CaptureError::Denied);
                after.run();
            }
            Authorization::Authorized => open(&*self.backend, feed),
            Authorization::NotDetermined => {
                let backend = self.backend.clone();
                self.backend.request_access(Box::new(move |granted| {
                    if granted {
                        open(&*backend, feed);
                    } else {
                        let after = lock(&feed).fail(CaptureError::Denied);
                        after.run();
                    }
                }));
            }
        }
        rx
    }
}

/// Releases the input once the start is given up (its receiver dropped),
/// whether or not the input delivers anything.
struct GivenUp(Weak<Mutex<Feed>>);

impl Wake for GivenUp {
    fn wake(self: Arc<Self>) {
        let Some(feed) = self.0.upgrade() else { return };
        let mut f = lock(&feed);
        let after = if f.reply.as_ref().is_some_and(|r| r.is_canceled()) {
            f.finish()
        } else {
            After::default()
        };
        drop(f);
        after.run();
    }
}

/// Opens the input for `feed`, unless the start was already given up.
fn open<B: Backend>(backend: &B, feed: Shared) {
    let waker = Waker::from(Arc::new(GivenUp(Arc::downgrade(&feed))));
    let given_up = lock(&feed).reply.as_mut().is_none_or(|reply| {
        reply
            .poll_canceled(&mut Context::from_waker(&waker))
            .is_ready()
    });
    if given_up {
        return;
    }
    let tapped = feed.clone();
    let tap: Tap = Box::new(move |samples, rate| {
        let after = lock(&tapped).tap(&tapped, samples, rate);
        after.run();
    });
    let ending = feed.clone();
    let ended: Ended = Box::new(move || {
        let mut f = lock(&ending);
        let after = if f.reply.is_some() {
            // It stopped before it was heard: the open failed after all.
            f.fail(CaptureError::Failed(START_FAILED.to_owned()))
        } else {
            f.finish()
        };
        drop(f);
        after.run();
    });
    let opened: Opened = Box::new(move |result| {
        let mut f = lock(&feed);
        let after = match result {
            Err(err) => f.fail(err),
            // Given up meanwhile (stopped, or the receiver went): release.
            Ok(engine) if f.done => After {
                reply: None,
                release: Some(engine),
            },
            Ok(engine) => {
                f.engine = Some(engine);
                f.opened = true;
                f.settle(&feed)
            }
        };
        drop(f);
        after.run();
    });
    backend.open(tap, ended, opened);
}

/// The live microphone the composer holds.
struct MicCapture {
    feed: Shared,
    engine: Option<Box<dyn Engine>>,
}

impl MicCapture {
    fn release(&mut self) {
        let after = lock(&self.feed).finish();
        after.run();
        // Stops the input and releases the device, outside the lock (the
        // backend may wait for its thread).
        drop(self.engine.take());
    }
}

impl Capture for MicCapture {
    fn stop(&mut self) {
        self.release();
    }
}

impl Drop for MicCapture {
    fn drop(&mut self) {
        self.release();
    }
}
