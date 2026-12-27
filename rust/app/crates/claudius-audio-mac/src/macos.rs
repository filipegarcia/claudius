//! The macOS [`Backend`] (U07c3a): the microphone through AVFoundation.
//! Deliberately thin and never run by a test (it would put the system's
//! microphone prompt on the user's screen): every decision is
//! [`crate::mic`]'s. The real-microphone check is the owner's, from the app.
//!
//! - **Authorization:** `+[AVCaptureDevice authorizationStatusForMediaType:
//!   AVMediaTypeAudio]` (no prompt) and `requestAccessForMediaType:
//!   completionHandler:` (the prompt, when never asked), as Chromium asks
//!   before it opens the device.
//! - **The input:** an `AVAudioEngine` whose input node has voice
//!   processing on: Apple's voice processing I/O, with echo cancellation,
//!   noise suppression and automatic gain control, the browser's three
//!   `getUserMedia` constraints. Other audio is ducked as little as the
//!   system allows (macOS 14 and later): Chromium's own echo canceller
//!   doesn't duck at all. A system where voice processing can't be turned
//!   on captures without it (the constraints are hints in the browser too).
//! - **The tap:** at the input's own format (the hardware rate), its first
//!   channel as Float32, handed to the [`Tap`] on the audio thread. The
//!   tap's work (the resampler, a channel send) is short.
//! - **The thread:** each capture's engine lives on one thread of its own,
//!   which sets it up, starts it, waits for the stop (or for the engine to
//!   stop by itself: a configuration change it doesn't restart from, such
//!   as the device going away), and tears it down. `AVAudioEngine` isn't
//!   `Send`, so it never leaves that thread; the [`Engine`] the capture
//!   holds is only the way to tell the thread to stop.

use std::ptr::NonNull;
use std::sync::Mutex;
use std::sync::mpsc;

use block2::RcBlock;
use claudius_composer::voice::CaptureError;
use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send, sel};
use objc2_avf_audio::{
    AVAudioCommonFormat, AVAudioEngine, AVAudioEngineConfigurationChangeNotification,
    AVAudioPCMBuffer, AVAudioTime, AVAudioVoiceProcessingOtherAudioDuckingConfiguration,
    AVAudioVoiceProcessingOtherAudioDuckingLevel,
};
use objc2_foundation::{
    NSBundle, NSLocale, NSNotification, NSNotificationCenter, NSObjectProtocol, NSString,
};

use crate::mic::{Authorization, Backend, Ended, Engine, Opened, START_FAILED, Tap};

/// The tap's buffer, in frames (a request: the engine picks its own size).
const TAP_FRAMES: u32 = 4_096;

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    /// `AVMediaTypeAudio` (`AVMediaFormat.h`), an `NSString` constant.
    static AVMediaTypeAudio: Option<&'static NSString>;
}

/// The media type of the microphone, for `AVCaptureDevice`.
fn media_type_audio() -> Option<&'static NSString> {
    // SAFETY: a constant AVFoundation exports, initialised before any Rust
    // code runs (the framework is linked); read only.
    unsafe { AVMediaTypeAudio }
}

/// Whether the main bundle's `Info.plist` declares
/// `NSMicrophoneUsageDescription`: macOS terminates a process that
/// touches the microphone without one.
pub(crate) fn microphone_declared() -> bool {
    let key = NSString::from_str("NSMicrophoneUsageDescription");
    NSBundle::mainBundle()
        .objectForInfoDictionaryKey(&key)
        .is_some()
}

/// The first of the user's preferred languages (`navigator.language`).
pub(crate) fn preferred_language() -> Option<String> {
    let languages = NSLocale::preferredLanguages();
    languages
        .firstObject()
        .map(|tag| tag.to_string())
        .filter(|tag| !tag.is_empty())
}

/// The macOS microphone.
pub struct AvBackend;

impl Backend for AvBackend {
    fn authorization(&self) -> Authorization {
        let Some(audio) = media_type_audio() else {
            return Authorization::Denied;
        };
        // SAFETY: `+[AVCaptureDevice authorizationStatusForMediaType:]`
        // takes an `AVMediaType` (an `NSString`) and returns an
        // `AVAuthorizationStatus` (`NSInteger`); it never prompts. The class
        // exists: AVFoundation is linked (`AVMediaTypeAudio` above).
        let status: isize =
            unsafe { msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: audio] };
        match status {
            0 => Authorization::NotDetermined,
            1 => Authorization::Restricted,
            3 => Authorization::Authorized,
            _ => Authorization::Denied,
        }
    }

    fn request_access(&self, done: Box<dyn FnOnce(bool) + Send>) {
        let Some(audio) = media_type_audio() else {
            done(false);
            return;
        };
        let done = Mutex::new(Some(done));
        let block = RcBlock::new(move |granted: Bool| {
            let done = done.lock().ok().and_then(|mut d| d.take());
            if let Some(done) = done {
                done(granted.as_bool());
            }
        });
        // SAFETY: `+[AVCaptureDevice requestAccessForMediaType:
        // completionHandler:]` takes an `AVMediaType` and a `void (^)(BOOL)`
        // block, which it copies and calls once on an arbitrary queue. The
        // block's only capture is a `Mutex` around a `Send` closure, so
        // calling it from another thread is sound.
        unsafe {
            let _: () = msg_send![
                class!(AVCaptureDevice),
                requestAccessForMediaType: audio,
                completionHandler: &*block
            ];
        }
    }

    fn open(&self, tap: Tap, ended: Ended, opened: Opened) {
        let spawned = std::thread::Builder::new()
            .name("claudius-mic".into())
            .spawn(move || run(tap, ended, opened));
        if let Err(e) = spawned {
            eprintln!("[audio] the capture thread didn't start: {e}");
        }
    }
}

/// What the capture's thread waits for.
enum Command {
    /// The capture stopped or was released.
    Stop,
    /// The engine's configuration changed (it may have stopped itself).
    Changed,
}

/// The running input: tells its thread to stop when dropped.
struct AvEngine {
    commands: mpsc::Sender<Command>,
}

impl Engine for AvEngine {}

impl Drop for AvEngine {
    fn drop(&mut self) {
        // A thread already gone (the engine ended by itself) needs nothing.
        let _ = self.commands.send(Command::Stop);
    }
}

/// One capture, on its own thread: set up and start the engine, report,
/// wait for the stop, tear down.
fn run(tap: Tap, ended: Ended, opened: Opened) {
    let (commands, waiting) = mpsc::channel();
    let started = autoreleasepool(|_| start(tap, commands.clone()));
    let (engine, observer) = match started {
        Ok(running) => running,
        Err(err) => {
            opened(Err(err));
            return;
        }
    };
    opened(Ok(Box::new(AvEngine { commands })));
    let mut ended = Some(ended);
    while let Ok(command) = waiting.recv() {
        match command {
            Command::Stop => break,
            // SAFETY: `isRunning` is a plain property read on the engine's
            // own thread.
            Command::Changed if unsafe { !engine.isRunning() } => {
                if let Some(ended) = ended.take() {
                    ended();
                }
                break;
            }
            Command::Changed => {}
        }
    }
    autoreleasepool(|_| teardown(&engine, &observer));
}

/// The configuration-change observer: its center and token.
struct Observer {
    center: objc2::rc::Retained<NSNotificationCenter>,
    token: objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn NSObjectProtocol>>,
}

/// Sets the engine up with voice processing, taps its input and starts it.
fn start(
    tap: Tap,
    commands: mpsc::Sender<Command>,
) -> Result<(objc2::rc::Retained<AVAudioEngine>, Observer), CaptureError> {
    // SAFETY: `+[AVAudioEngine new]` makes a stopped engine; the engine and
    // its input node stay on this thread.
    let engine = unsafe { AVAudioEngine::new() };
    // SAFETY: the input node of a stopped engine (made on first access).
    let input = unsafe { engine.inputNode() };
    // SAFETY: voice processing is set while the engine is stopped, as the
    // header requires; a failure is returned, not raised.
    match unsafe { input.setVoiceProcessingEnabled_error(true) } {
        Ok(()) => {
            let duck = sel!(setVoiceProcessingOtherAudioDuckingConfiguration:);
            if input.respondsToSelector(duck) {
                let least = AVAudioVoiceProcessingOtherAudioDuckingConfiguration {
                    enableAdvancedDucking: Bool::NO,
                    duckingLevel: AVAudioVoiceProcessingOtherAudioDuckingLevel::Min,
                };
                // SAFETY: the setter exists (checked: macOS 14 and later)
                // and takes the configuration struct by value.
                unsafe { input.setVoiceProcessingOtherAudioDuckingConfiguration(least) };
            }
        }
        Err(e) => eprintln!(
            "[audio] voice processing is off: {}",
            e.localizedDescription()
        ),
    }
    // SAFETY: the input's output format on bus 0, read on this thread
    // while the engine is stopped.
    let format = unsafe { input.outputFormatForBus(0) };
    // SAFETY: plain property reads of a format object.
    let (rate, channels, float, interleaved) = unsafe {
        (
            format.sampleRate(),
            format.channelCount() as usize,
            format.commonFormat() == AVAudioCommonFormat::PCMFormatFloat32,
            format.isInterleaved(),
        )
    };
    // No input device: the hardware format has no channels or no rate
    // (`NotFoundError`).
    if channels == 0 || rate.is_nan() || rate <= 0.0 {
        return Err(CaptureError::NoDevice);
    }
    if !float {
        return Err(CaptureError::Failed(START_FAILED.to_owned()));
    }
    // The tap and the interleaved copy's buffer behind a lock: a block is
    // `Fn`, and AVFAudio calls it from its audio thread.
    let state = Mutex::new((tap, Vec::<f32>::new()));
    let block = RcBlock::new(
        move |buffer: NonNull<AVAudioPCMBuffer>, _when: NonNull<AVAudioTime>| {
            let Ok(mut state) = state.lock() else {
                return;
            };
            let (tap, copy) = &mut *state;
            // SAFETY: AVFAudio hands the tap a live buffer for the call.
            let buffer = unsafe { buffer.as_ref() };
            // SAFETY: plain reads of the buffer's length and data pointers.
            let (frames, data) =
                unsafe { (buffer.frameLength() as usize, buffer.floatChannelData()) };
            if data.is_null() || frames == 0 {
                return;
            }
            // SAFETY: a non-null `floatChannelData` points at one pointer
            // per channel (the format is Float32, checked above); the first
            // channel's holds `frameLength` samples deinterleaved, or
            // `frameLength * channels` interleaved ones, valid for the call.
            let samples: &[f32] = unsafe {
                let first = (*data).as_ptr();
                if interleaved {
                    let all = std::slice::from_raw_parts(first, frames * channels);
                    copy.clear();
                    copy.extend(all.iter().step_by(channels));
                    copy
                } else {
                    std::slice::from_raw_parts(first, frames)
                }
            };
            tap(samples, rate);
        },
    );
    // SAFETY: bus 0 of the input node has no tap yet; the format is the
    // node's own output format; the engine copies the block and calls it on
    // its audio thread until the tap is removed. The block's captures are
    // a `Mutex` around `Send` data and plain values, so calling it from
    // that thread is sound.
    unsafe {
        input.installTapOnBus_bufferSize_format_block(
            0,
            TAP_FRAMES,
            Some(&format),
            RcBlock::as_ptr(&block),
        );
    }
    let center = NSNotificationCenter::defaultCenter();
    let changed = RcBlock::new(move |_: NonNull<NSNotification>| {
        let _ = commands.send(Command::Changed);
    });
    let engine_object: &AnyObject = &engine;
    // SAFETY: the center copies the block, whose only capture is an owned,
    // thread-safe sender; the observer is removed in `teardown`. The name is
    // AVFAudio's constant, the object the engine it is posted for.
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(AVAudioEngineConfigurationChangeNotification),
            Some(engine_object),
            None,
            &changed,
        )
    };
    let observer = Observer { center, token };
    // SAFETY: prepare and start a configured engine on its own thread; a
    // failed start is returned as an `NSError`.
    let started = unsafe {
        engine.prepare();
        engine.startAndReturnError()
    };
    if let Err(e) = started {
        eprintln!(
            "[audio] the input didn't start: {}",
            e.localizedDescription()
        );
        teardown(&engine, &observer);
        return Err(CaptureError::Failed(START_FAILED.to_owned()));
    }
    Ok((engine, observer))
}

/// Removes the tap and the observer and stops the engine.
fn teardown(engine: &AVAudioEngine, observer: &Observer) {
    // SAFETY: on the engine's own thread: removing bus 0's tap (installed in
    // `start`) and stopping the engine release the device; the token is the
    // one registered on this center.
    unsafe {
        engine.inputNode().removeTapOnBus(0);
        engine.stop();
        observer.center.removeObserver(observer.token.as_ref());
    }
}
