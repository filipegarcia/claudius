//! The microphone's behaviour (U07c3a) over a fake backend: no device is
//! opened and the OS is never asked. The fake answers the authorization,
//! the request and the open as each test says, and plays buffers into the
//! tap.

use std::sync::{Arc, Mutex, MutexGuard};

use claudius_audio_mac::mic::{
    Authorization, Backend, Ended, Engine, Mic, NO_SOUND, Opened, SILENCE_REFUSAL_SECS,
    START_FAILED, Tap,
};
use claudius_composer::view::{AudioSource, Capture};
use claudius_composer::voice::{CaptureError, PERMISSION_DENIED, Resampler};
use futures::channel::{mpsc, oneshot};

type Started = oneshot::Receiver<Result<Box<dyn Capture>, CaptureError>>;

#[derive(Default)]
struct State {
    auth: Option<Authorization>,
    requests: Vec<Box<dyn FnOnce(bool) + Send>>,
    requested: usize,
    /// What the open answers; `None` holds it for [`Fake::finish_open`].
    open_with: Option<Result<(), CaptureError>>,
    opens: usize,
    held_open: Option<Opened>,
    tap: Option<Tap>,
    ended: Option<Ended>,
    /// Engines handed out and not yet dropped (the device held).
    live: usize,
}

/// The OS, as the test says. Clones share one.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State>>);

struct FakeEngine(Arc<Mutex<State>>);

impl Engine for FakeEngine {}

impl Drop for FakeEngine {
    fn drop(&mut self) {
        self.0.lock().unwrap().live -= 1;
    }
}

impl Fake {
    fn new(auth: Authorization) -> Fake {
        let fake = Fake::default();
        fake.lock().auth = Some(auth);
        fake.lock().open_with = Some(Ok(()));
        fake
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Answers the waiting requests (the OS prompt's answer).
    fn answer(&self, granted: bool) {
        let requests = std::mem::take(&mut self.lock().requests);
        for done in requests {
            done(granted);
        }
    }

    /// Answers a held open with a running engine.
    fn finish_open(&self) {
        let opened = self.lock().held_open.take().expect("an open is held");
        self.lock().live += 1;
        opened(Ok(Box::new(FakeEngine(self.0.clone()))));
    }

    /// Plays one buffer into the tap (the audio thread).
    fn play(&self, samples: &[f32], rate: f64) {
        let mut tap = self.lock().tap.take().expect("the input is tapped");
        tap(samples, rate);
        self.lock().tap = Some(tap);
    }

    /// The input stops by itself (unplugged).
    fn end(&self) {
        let ended = self.lock().ended.take().expect("the input can end");
        ended();
    }

    fn live(&self) -> usize {
        self.lock().live
    }

    /// How often the OS was asked, and the input opened.
    fn counts(&self) -> (usize, usize) {
        let g = self.lock();
        (g.requested, g.opens)
    }
}

impl Backend for Fake {
    fn authorization(&self) -> Authorization {
        self.lock().auth.expect("the test set an authorization")
    }

    fn request_access(&self, done: Box<dyn FnOnce(bool) + Send>) {
        let mut g = self.lock();
        g.requested += 1;
        g.requests.push(done);
    }

    fn open(&self, tap: Tap, ended: Ended, opened: Opened) {
        let mut g = self.lock();
        g.opens += 1;
        g.tap = Some(tap);
        g.ended = Some(ended);
        match g.open_with.clone() {
            None => g.held_open = Some(opened),
            Some(Err(err)) => {
                drop(g);
                opened(Err(err));
            }
            Some(Ok(())) => {
                g.live += 1;
                drop(g);
                opened(Ok(Box::new(FakeEngine(self.0.clone()))));
            }
        }
    }
}

fn start(fake: &Fake) -> (Started, mpsc::UnboundedReceiver<Vec<u8>>) {
    let (tx, rx) = mpsc::unbounded();
    (Mic::new(fake.clone()).start(tx), rx)
}

/// The start's answer, if it came.
fn answer(started: &mut Started) -> Option<Result<Box<dyn Capture>, CaptureError>> {
    started.try_recv().expect("the start wasn't dropped")
}

/// The chunks queued so far, and whether the channel is closed.
fn drain(rx: &mut mpsc::UnboundedReceiver<Vec<u8>>) -> (Vec<Vec<u8>>, bool) {
    let mut out = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(chunk) => out.push(chunk),
            Err(mpsc::TryRecvError::Closed) => return (out, true),
            Err(mpsc::TryRecvError::Empty) => return (out, false),
        }
    }
}

/// A 440 Hz tone, `n` samples at `rate`, from sample `from`.
fn tone(from: usize, n: usize, rate: f64) -> Vec<f32> {
    (from..from + n)
        .map(|i| (i as f64 * 440.0 * std::f64::consts::TAU / rate).sin() as f32 * 0.5)
        .collect()
}

#[test]
fn an_authorized_mic_is_handed_over_on_its_first_sound_and_resampled_as_the_worklet() {
    for rate in [48_000.0, 44_100.0] {
        let fake = Fake::new(Authorization::Authorized);
        let (mut started, mut rx) = start(&fake);
        assert_eq!(fake.lock().requested, 0, "no prompt when authorized");
        assert_eq!(fake.lock().opens, 1);
        assert!(answer(&mut started).is_none(), "not heard yet");

        // Two render quanta of a tone at the hardware rate.
        let (a, b) = (tone(0, 4_800, rate), tone(4_800, 4_800, rate));
        fake.play(&a, rate);
        let capture = answer(&mut started).expect("heard").expect("a capture");
        fake.play(&b, rate);

        let mut worklet = Resampler::new(rate);
        let mut want = worklet.process(&a);
        want.extend(worklet.process(&b));
        let (got, closed) = drain(&mut rx);
        assert!(!closed);
        assert!(!want.is_empty() && want.iter().all(|c| c.len() == 1_600));
        assert_eq!(got, want, "16 kHz Int16 in 800-sample chunks at {rate}");
        assert_eq!(fake.live(), 1);
        drop(capture);
        assert_eq!(fake.live(), 0, "dropping the capture releases the device");
    }
}

#[test]
fn a_denied_or_restricted_mic_fails_with_the_permission_message_without_asking() {
    for auth in [Authorization::Denied, Authorization::Restricted] {
        let fake = Fake::new(auth);
        let (mut started, mut rx) = start(&fake);
        let err = answer(&mut started)
            .expect("at once")
            .err()
            .expect("refused");
        assert_eq!(err, CaptureError::Denied);
        assert_eq!(err.message(), PERMISSION_DENIED);
        assert_eq!(fake.counts(), (0, 0));
        assert!(drain(&mut rx).1, "no chunks will come");
    }
}

#[test]
fn an_undetermined_mic_asks_first_and_opens_only_when_granted() {
    let fake = Fake::new(Authorization::NotDetermined);
    let (mut started, _rx) = start(&fake);
    assert_eq!(fake.lock().requested, 1, "the OS prompt");
    assert_eq!(fake.lock().opens, 0, "nothing opened while it asks");
    assert!(answer(&mut started).is_none());
    fake.answer(true);
    assert_eq!(fake.lock().opens, 1);
    fake.play(&tone(0, 480, 48_000.0), 48_000.0);
    assert!(answer(&mut started).unwrap().is_ok());

    let fake = Fake::new(Authorization::NotDetermined);
    let (mut started, _rx) = start(&fake);
    fake.answer(false);
    assert_eq!(
        answer(&mut started).unwrap().err(),
        Some(CaptureError::Denied)
    );
    assert_eq!(fake.lock().opens, 0);
}

#[test]
fn only_silence_says_that_no_sound_comes_and_releases_the_mic() {
    let rate = 48_000.0;
    let fake = Fake::new(Authorization::Authorized);
    let (mut started, mut rx) = start(&fake);
    let quantum = vec![0.0f32; 4_800];
    let quanta = (rate * SILENCE_REFUSAL_SECS) as usize / quantum.len();
    for _ in 0..quanta - 1 {
        fake.play(&quantum, rate);
    }
    assert!(
        answer(&mut started).is_none(),
        "still listening for a sound"
    );
    fake.play(&quantum, rate);
    let err = answer(&mut started).unwrap().err().expect("refused");
    assert_eq!(err, CaptureError::Failed(NO_SOUND.into()));
    assert_eq!(fake.live(), 0, "the device is released");
    let (chunks, closed) = drain(&mut rx);
    assert!(chunks.is_empty() && closed, "no silence is sent");
    // A late buffer goes nowhere.
    fake.play(&tone(0, 4_800, rate), rate);
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_late_first_sound_keeps_the_silence_before_it_in_order() {
    let rate = 48_000.0;
    let fake = Fake::new(Authorization::Authorized);
    let (mut started, mut rx) = start(&fake);
    let silence = vec![0.0f32; 24_000];
    fake.play(&silence, rate);
    assert!(answer(&mut started).is_none());
    let voice = tone(0, 4_800, rate);
    fake.play(&voice, rate);
    assert!(answer(&mut started).unwrap().is_ok());
    let mut worklet = Resampler::new(rate);
    let mut want = worklet.process(&silence);
    want.extend(worklet.process(&voice));
    assert_eq!(drain(&mut rx).0, want, "the held chunks come first");
}

#[test]
fn stop_closes_the_chunks_and_releases_the_device() {
    let rate = 48_000.0;
    let fake = Fake::new(Authorization::Authorized);
    let (mut started, mut rx) = start(&fake);
    fake.play(&tone(0, 4_800, rate), rate);
    let mut capture = answer(&mut started).unwrap().unwrap();
    drain(&mut rx);
    capture.stop();
    assert_eq!(fake.live(), 0);
    fake.play(&tone(4_800, 4_800, rate), rate);
    let (chunks, closed) = drain(&mut rx);
    assert!(chunks.is_empty() && closed, "track.stop(): nothing more");
    drop(capture);
    assert_eq!(fake.live(), 0);
}

#[test]
fn an_input_that_ends_by_itself_closes_the_chunks() {
    let rate = 48_000.0;
    let fake = Fake::new(Authorization::Authorized);
    let (mut started, mut rx) = start(&fake);
    fake.play(&tone(0, 4_800, rate), rate);
    let capture = answer(&mut started).unwrap().unwrap();
    drain(&mut rx);
    fake.end();
    assert!(drain(&mut rx).1, "the composer reads the microphone ending");
    drop(capture);
    assert_eq!(fake.live(), 0);

    // Before it was heard, the start fails as Chromium's unreadable device.
    let fake = Fake::new(Authorization::Authorized);
    let (mut started, _rx) = start(&fake);
    fake.end();
    assert_eq!(
        answer(&mut started).unwrap().err(),
        Some(CaptureError::Failed(START_FAILED.into()))
    );
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_failed_open_is_the_starts_error() {
    for err in [
        CaptureError::NoDevice,
        CaptureError::Failed(START_FAILED.into()),
    ] {
        let fake = Fake::new(Authorization::Authorized);
        fake.lock().open_with = Some(Err(err.clone()));
        let (mut started, mut rx) = start(&fake);
        assert_eq!(answer(&mut started).unwrap().err(), Some(err));
        assert!(drain(&mut rx).1);
    }
}

#[test]
fn a_capture_nobody_takes_is_released() {
    let rate = 48_000.0;
    // The dictation ends while the input warms up: it is released at once,
    // without a buffer from it.
    let fake = Fake::new(Authorization::Authorized);
    let (started, _rx) = start(&fake);
    assert_eq!(fake.live(), 1);
    drop(started);
    assert_eq!(fake.live(), 0);
    fake.play(&vec![0.0; 480], rate);
    assert_eq!(fake.live(), 0);

    // ...or it is heard first and handed to nobody.
    let fake = Fake::new(Authorization::Authorized);
    fake.lock().open_with = None;
    let (mut started, _rx) = start(&fake);
    fake.play(&tone(0, 480, rate), rate);
    assert!(answer(&mut started).is_none(), "heard, but not open yet");
    drop(started);
    fake.finish_open();
    assert_eq!(fake.live(), 0, "opened for nobody: released");

    // ...or while the OS asks: nothing is opened.
    let fake = Fake::new(Authorization::NotDetermined);
    let (started, _rx) = start(&fake);
    drop(started);
    fake.answer(true);
    assert_eq!((fake.counts().1, fake.live()), (0, 0));
}

#[test]
fn the_capture_waits_for_both_the_open_and_the_first_sound() {
    let rate = 48_000.0;
    let fake = Fake::new(Authorization::Authorized);
    fake.lock().open_with = None;
    let (mut started, mut rx) = start(&fake);
    // The tap may run before the open reports.
    let first = tone(0, 4_800, rate);
    fake.play(&first, rate);
    assert!(answer(&mut started).is_none());
    fake.finish_open();
    let capture = answer(&mut started).unwrap().unwrap();
    assert_eq!(drain(&mut rx).0, Resampler::new(rate).process(&first));
    assert_eq!(fake.live(), 1);
    drop(capture);
    assert_eq!(fake.live(), 0);
}
