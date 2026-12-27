//! The macOS microphone for voice dictation (U07c3a): what
//! `getUserMedia({ audio: { echoCancellation, noiseSuppression,
//! autoGainControl, channelCount: 1 } })` and the recorder worklet give the
//! TS (useVoice.ts:391, `voice-recorder-worklet.js`), behind the composer's
//! [`AudioSource`](claudius_composer::view::AudioSource).
//!
//! - [`mic`] is the whole behaviour, with no `unsafe`: the refusal check
//!   (`AVCaptureDevice`'s authorization: denied or restricted is the TS's
//!   `NotAllowedError` message, not determined asks first), the input's
//!   buffers through [`Resampler`](claudius_composer::voice::Resampler) into
//!   16 kHz Int16 chunks, digital silence read as a refused microphone (the
//!   fallback: macOS hands a process it hasn't granted the microphone zeros,
//!   not an error), the capture's stop and release, and an input that stops
//!   on its own (a device unplugged: the track's `ended`). It runs over the
//!   [`mic::Backend`] trait, so the tests drive it with a fake and never
//!   open a device.
//! - `macos` (macOS only) is the thin [`mic::Backend`] over AVFoundation:
//!   `AVAudioEngine`'s input node with voice processing on (echo
//!   cancellation, noise suppression and gain control, Chromium's three
//!   constraints) and the least ducking of other audio, tapped at the
//!   hardware format on a thread of its own. It holds every `unsafe` block of
//!   the microphone, each with its reason. Nothing runs it in a test: it
//!   would ask for the microphone on the user's screen.
//! - [`platform_audio`] is the app's microphone: only in a bundle whose
//!   `Info.plist` declares `NSMicrophoneUsageDescription` (macOS kills a
//!   process that touches the microphone without one; `claudius-bundle`
//!   writes it, and the signature's `com.apple.security.device.audio-input`
//!   entitlement). A test binary or `cargo run` has none, so it gets no
//!   microphone and shows no mic button, as the TS without `getUserMedia`.
//! - [`preferred_language`] is `navigator.language` on macOS: the first of
//!   `NSLocale.preferredLanguages`, as Chromium takes it.

#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

use std::sync::Arc;

use claudius_composer::view::AudioSource;

pub mod mic;

#[cfg(target_os = "macos")]
mod macos;

/// The platform's microphone, or `None` where there is none to ask for:
/// off macOS, and on macOS outside a bundle that declares
/// `NSMicrophoneUsageDescription`. Nothing is opened here; the device is
/// asked for on the first [`AudioSource::start`]. The bundle is read once
/// per process (the shell asks each frame until it has a microphone).
pub fn platform_audio() -> Option<Arc<dyn AudioSource>> {
    #[cfg(target_os = "macos")]
    {
        static DECLARED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *DECLARED.get_or_init(macos::microphone_declared) {
            return Some(Arc::new(mic::Mic::new(macos::AvBackend)));
        }
    }
    None
}

/// `navigator.language` from the system: the first of macOS's preferred
/// languages (`en-US`, `pt-PT`, `zh-Hans-CN`); `None` off macOS or with
/// none set.
pub fn preferred_language() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        return macos::preferred_language();
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_binary_outside_a_declaring_bundle_has_no_microphone() {
        // The test binary's Info.plist (none) declares no microphone use:
        // no source, so nothing could ever open the device here.
        assert!(platform_audio().is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_language_is_a_bcp47_tag_from_the_system() {
        let tag = preferred_language().expect("macOS always has a preferred language");
        assert!(!tag.is_empty() && !tag.contains('_'), "{tag}");
    }
}
