//! Voice dictation (U07c3), pure: `lib/client/useVoice.ts` (the session
//! state, the 6,400-byte upload batches and the buffer until the upstream
//! is ready, the SSE transcript's events, stop and stop-for-send),
//! `public/voice-recorder-worklet.js` (16 kHz mono Int16 in 800-sample
//! chunks), `lib/shared/voice-stop-notice.ts` (CC 2.1.307's self-stop
//! notice), PromptInput's join of dictation onto typed text
//! (PromptInput.tsx:794) and its mic button's look (:2249).
//!
//! [`Voice`] holds `useVoice`'s state (`stateRef` and the `listening` /
//! `error` / `notice` states) and returns what the hook does as
//! [`VoiceOut`]s, in its order: open the event source, start or stop the
//! microphone, POST a chunk or the close, hand a transcript to the
//! composer. The host runs them and reports back: the stream's events
//! ([`Voice::stream_event`], one [`StreamEvent`] per dispatched browser
//! event), the microphone's chunks ([`Voice::audio`]), a chunk POST's
//! status ([`Voice::chunk_settled`]), a microphone that failed to start
//! ([`Voice::capture_failed`]). The composer model ([`crate::model`])
//! owns one and applies its transcripts with [`Dictation`].
//!
//! [`Resampler`] is the worklet: linear interpolation down to 16 kHz with
//! its running read cursor and hold-last at a quantum's end, the Int16
//! conversion, and 800-sample chunks. The microphone itself is the host's
//! (`crate::view::AudioSource`).

use claudius_agent::js;
use serde_json::Value;

/// The worklet's output rate (`TARGET_SAMPLE_RATE`).
pub const TARGET_SAMPLE_RATE: f64 = 16_000.0;
/// The worklet's chunk: 50 ms at 16 kHz (`TARGET_CHUNK_SAMPLES`), 1,600
/// bytes.
pub const TARGET_CHUNK_SAMPLES: usize = 800;
/// `UPLOAD_BATCH_BYTES` (useVoice.ts:94): 200 ms of 16 kHz Int16.
pub const UPLOAD_BATCH_BYTES: usize = 6_400;
/// `VOICE_TEXT_KEPT` (voice-stop-notice.ts:26).
pub const VOICE_TEXT_KEPT: &str = "The text so far is kept.";
/// `VOICE_IDLE_TIMEOUT_REASON` (voice-stop-notice.ts:53).
pub const VOICE_IDLE_TIMEOUT_REASON: &str = "idle-timeout";
/// `VOICE_HIDDEN_STOP_MS` (voice-stop-notice.ts:44, CC 2.1.332): how long
/// Claudius may stay hidden before dictation stops.
pub const VOICE_HIDDEN_STOP_MS: f64 = 30_000.0;
/// `VOICE_SEND_TAIL_TIMEOUT_MS` (voice-send-tail.ts:17, CC 2.1.335).
pub const VOICE_SEND_TAIL_TIMEOUT_MS: f64 = 2_500.0;
/// `VOICE_CLOSE_DRAIN_TIMEOUT_MS` (voice-send-tail.ts:24, CC 2.1.335).
pub const VOICE_CLOSE_DRAIN_TIMEOUT_MS: f64 = 1_500.0;
/// Failed chunk uploads in a row after which dictation ends: 2 s of audio.
pub const MAX_FAILED_UPLOADS: usize = 10;
/// Chunks kept while the service isn't ready: 30 s of audio.
pub const MAX_PENDING_CHUNKS: usize = 600;
/// What the box says when no account can dictate.
pub const NO_ACCOUNT: &str = "Dictation needs a Claude account that is signed in with a token. Choose one on the Usage page.";
/// `MAX_REASON_CHARS` (voice-stop-notice.ts:29), UTF-16 units.
const MAX_REASON_CHARS: usize = 120;
/// The capture's `NotAllowedError` message (useVoice.ts:439).
pub const PERMISSION_DENIED: &str =
    "Microphone permission denied \u{2014} enable it for Claudius in System Settings.";
/// Chromium's `NotFoundError` message for `getUserMedia` with no input
/// device (`err.message`, useVoice.ts:441).
pub const NO_DEVICE: &str = "Requested device not found";

/// `/api/voice/stream?id=…&lang=…` (useVoice.ts:260; neither part is
/// encoded).
pub fn stream_url(session_id: &str, lang: &str) -> String {
    format!("/api/voice/stream?id={session_id}&lang={lang}")
}

/// `/api/voice/chunk?id=…` (useVoice.ts:214).
pub fn chunk_url(session_id: &str) -> String {
    format!("/api/voice/chunk?id={session_id}")
}

/// `/api/voice/close?id=…` (useVoice.ts:447).
pub fn close_url(session_id: &str) -> String {
    format!("/api/voice/close?id={session_id}")
}

/// `navigator.language.split("-")[0]` (useVoice.ts:256), `"en"` without
/// a language.
pub fn language_of(tag: &str) -> String {
    if tag.is_empty() {
        return "en".into();
    }
    tag.split('-').next().unwrap_or_default().to_owned()
}

/// `navigator.language` from a POSIX locale (`$LANG`: `en_US.UTF-8` is
/// `en-US`); none, an empty one, `C` or `POSIX` give `fallback`. Chromium
/// on macOS reads the system's preferred languages instead; the port reads
/// the environment (no CoreFoundation in the app's dependencies).
pub fn posix_language(lang: Option<&str>, fallback: &str) -> String {
    let tag = lang
        .unwrap_or_default()
        .split(['.', '@'])
        .next()
        .unwrap_or_default();
    if tag.is_empty() || tag == "C" || tag == "POSIX" {
        return fallback.to_owned();
    }
    tag.replace('_', "-")
}

/// A session id the renderer owns: `crypto.randomUUID()` without its
/// dashes (useVoice.ts:248).
pub fn session_id_of(uuid: &str) -> String {
    uuid.replace('-', "")
}

// ------------------------------------------------------------ the notice

/// What ended a session the user didn't stop (`VoiceSelfStop`).
#[derive(Clone, Debug, PartialEq)]
pub enum SelfStop {
    /// The SSE `close` frame (`{ code, reason }`): the upstream closed, or
    /// the proxy's idle reaper.
    Close {
        code: Option<f64>,
        reason: Option<String>,
    },
    /// A chunk got `410 Gone`.
    Gone,
    /// CC 2.1.332: the user edited the message while dictating.
    Edited,
    /// CC 2.1.332: the microphone track ended.
    MicEnded,
    /// CC 2.1.332: Claudius stayed hidden for [`VOICE_HIDDEN_STOP_MS`].
    Hidden,
    /// The audio doesn't reach the server ([`MAX_FAILED_UPLOADS`],
    /// [`MAX_PENDING_CHUNKS`]).
    Unsent,
}

/// `cleanReason` (voice-stop-notice.ts:34): each run of control
/// characters becomes a space, whitespace runs collapse, the ends are
/// trimmed (JS whitespace); empty is none; past 120 UTF-16 units it is cut
/// to 119 and gets `…` (a cut inside a surrogate pair leaves U+FFFD, where
/// JS keeps the lone half).
fn clean_reason(reason: Option<&str>) -> Option<String> {
    let reason = reason?;
    let mut flat = String::with_capacity(reason.len());
    let mut in_run = false;
    for c in reason.chars() {
        // `[\u0000-\u001f\u007f]+` → " ", then `\s+` → " ": a run of either
        // kind is one space.
        if c <= '\u{1f}' || c == '\u{7f}' || js::is_whitespace(c) {
            if !in_run {
                flat.push(' ');
            }
            in_run = true;
        } else {
            flat.push(c);
            in_run = false;
        }
    }
    let flat = js::trim(&flat);
    if flat.is_empty() {
        return None;
    }
    let units: Vec<u16> = flat.encode_utf16().collect();
    if units.len() > MAX_REASON_CHARS {
        let head = String::from_utf16_lossy(&units[..MAX_REASON_CHARS - 1]);
        return Some(format!("{head}\u{2026}"));
    }
    Some(flat.to_owned())
}

/// `describeVoiceSelfStop` (voice-stop-notice.ts:68).
pub fn describe_self_stop(stop: &SelfStop) -> String {
    let (code, reason) = match stop {
        SelfStop::Gone => {
            return format!(
                "Dictation stopped \u{2014} the transcription session ended. {VOICE_TEXT_KEPT}"
            );
        }
        SelfStop::Edited => {
            return format!("Dictation stopped because you edited the message. {VOICE_TEXT_KEPT}");
        }
        SelfStop::MicEnded => {
            return format!(
                "Dictation stopped \u{2014} the microphone stopped sending audio. {VOICE_TEXT_KEPT}"
            );
        }
        SelfStop::Hidden => {
            return format!(
                "Dictation stopped \u{2014} Claudius was hidden for {} seconds. {VOICE_TEXT_KEPT}",
                (VOICE_HIDDEN_STOP_MS / 1000.0) as u64
            );
        }
        SelfStop::Unsent => {
            return format!(
                "Dictation stopped \u{2014} the audio couldn't be sent. {VOICE_TEXT_KEPT}"
            );
        }
        SelfStop::Close { code, reason } => (*code, clean_reason(reason.as_deref())),
    };
    if reason.as_deref() == Some(VOICE_IDLE_TIMEOUT_REASON) {
        return format!(
            "Dictation stopped \u{2014} no audio reached the transcription service for 30 seconds. {VOICE_TEXT_KEPT}"
        );
    }
    // 1000 is a normal closure: the service ended the session itself.
    match (code.filter(|c| *c != 1000.0), reason) {
        (None, Some(r)) => {
            format!("Dictation stopped by the transcription service: {r}. {VOICE_TEXT_KEPT}")
        }
        (None, None) => format!(
            "Dictation stopped \u{2014} the transcription service ended the session. {VOICE_TEXT_KEPT}"
        ),
        (Some(c), Some(r)) => format!(
            "Dictation stopped \u{2014} connection to the transcription service closed ({}: {r}). {VOICE_TEXT_KEPT}",
            js::number_to_string(c)
        ),
        (Some(c), None) => format!(
            "Dictation stopped \u{2014} connection to the transcription service closed ({}). {VOICE_TEXT_KEPT}",
            js::number_to_string(c)
        ),
    }
}

/// `parseVoiceCloseFrame` (voice-stop-notice.ts:68): a finite number
/// `code` and a string `reason` from the frame's JSON; anything else (no
/// data, junk) is none.
pub fn parse_close_frame(data: Option<&str>) -> (Option<f64>, Option<String>) {
    let Some(data) = data.filter(|d| !d.is_empty()) else {
        return (None, None);
    };
    let Ok(parsed) = js::json_parse(data) else {
        return (None, None);
    };
    let code = parsed
        .get("code")
        .and_then(Value::as_f64)
        .filter(|c| c.is_finite());
    let reason = parsed
        .get("reason")
        .and_then(Value::as_str)
        .map(str::to_owned);
    (code, reason)
}

/// `micToggleAction` result (voice-stop-notice.ts:120, CC 2.1.347).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicToggleAction {
    Start,
    Stop,
    Cancel,
}

/// `micToggleAction` (voice-stop-notice.ts:120, CC 2.1.347): clicking the
/// mic while still starting (`listening && !recording`) cancels at once.
pub fn mic_toggle_action(listening: bool, recording: bool) -> MicToggleAction {
    if !listening {
        MicToggleAction::Start
    } else if recording {
        MicToggleAction::Stop
    } else {
        MicToggleAction::Cancel
    }
}

/// A Send held until dictation ends, pinned to the session it was pressed in
/// (`PendingVoiceSend`, voice-send-tail.ts:27, CC 2.1.335).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingVoiceSend {
    pub session_id: Option<String>,
}

/// `voiceSendAction` result (voice-send-tail.ts:35, CC 2.1.335).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceSendAction {
    Ignore,
    Defer,
    Send,
}

/// `voiceSendAction` (voice-send-tail.ts:35, CC 2.1.335).
pub fn voice_send_action(listening: bool, pending: Option<&PendingVoiceSend>) -> VoiceSendAction {
    if pending.is_some() {
        VoiceSendAction::Ignore
    } else if listening {
        VoiceSendAction::Defer
    } else {
        VoiceSendAction::Send
    }
}

/// `heldVoiceSendStep` result (voice-send-tail.ts:51, CC 2.1.335).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldVoiceSendStep {
    Wait,
    Drop,
    Dispatch,
}

/// `heldVoiceSendStep` (voice-send-tail.ts:51, CC 2.1.335).
pub fn held_voice_send_step(
    pending: Option<&PendingVoiceSend>,
    listening: bool,
    session_id: Option<&str>,
) -> HeldVoiceSendStep {
    let Some(pending) = pending else {
        return HeldVoiceSendStep::Wait;
    };
    if pending.session_id.as_deref() != session_id {
        return HeldVoiceSendStep::Drop;
    }
    if listening {
        return HeldVoiceSendStep::Wait;
    }
    HeldVoiceSendStep::Dispatch
}

// ------------------------------------------------------------ the worklet

/// `VoiceRecorderProcessor` (voice-recorder-worklet.js): Float32 at the
/// capture's rate in, 16 kHz Int16 (little-endian, as `Int16Array` on
/// every platform the app runs on) out in 800-sample chunks.
#[derive(Clone, Debug)]
pub struct Resampler {
    /// Input samples per output sample (`sampleRate / 16000`).
    step: f64,
    /// The next unread input sample's index, relative to the quantum
    /// (`_inputCursor`): the fraction is the interpolation phase.
    cursor: f64,
    out: Vec<i16>,
}

impl Resampler {
    /// For a capture at `sample_rate` Hz.
    pub fn new(sample_rate: f64) -> Self {
        Resampler {
            step: sample_rate / TARGET_SAMPLE_RATE,
            cursor: 0.0,
            out: Vec::with_capacity(TARGET_CHUNK_SAMPLES),
        }
    }

    /// `process(inputs)` for one render quantum (`channel`, mono): the
    /// chunks it filled. An empty quantum (no track) emits nothing.
    pub fn process(&mut self, channel: &[f32]) -> Vec<Vec<u8>> {
        let mut chunks = Vec::new();
        if channel.is_empty() {
            return chunks;
        }
        let len = channel.len() as f64;
        let mut cursor = self.cursor;
        while cursor < len {
            let i0 = cursor.floor() as usize;
            let frac = cursor - i0 as f64;
            let s0 = f64::from(channel[i0]);
            // Hold-last past the quantum's end (no lookahead).
            let s1 = channel.get(i0 + 1).map_or(s0, |s| f64::from(*s));
            self.out.push(to_int16(s0 + (s1 - s0) * frac));
            if self.out.len() >= TARGET_CHUNK_SAMPLES {
                chunks.push(self.out.iter().flat_map(|s| s.to_le_bytes()).collect());
                self.out.clear();
            }
            cursor += self.step;
        }
        self.cursor = cursor - len;
        chunks
    }
}

/// `_toInt16` stored into an `Int16Array`: clamped to [-1, 1], scaled by
/// 32768 below zero and 32767 above, truncated (ToInt16; NaN is 0).
pub fn to_int16(sample: f64) -> i16 {
    let s = sample.clamp(-1.0, 1.0);
    let scaled = if s < 0.0 { s * 32768.0 } else { s * 32767.0 };
    scaled as i16
}

// ------------------------------------------------------------ the hook

/// A JS value as the mic shows it: its text (`${v}`) and its truthiness
/// (the title and the colour test `voice.error`, so `""` shows nothing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsText {
    pub text: String,
    pub truthy: bool,
}

impl JsText {
    fn plain(s: &str) -> JsText {
        JsText {
            text: s.to_owned(),
            truthy: !s.is_empty(),
        }
    }

    fn of(v: &Value) -> JsText {
        JsText {
            text: js::to_string(Some(v)),
            truthy: js::truthy(v),
        }
    }
}

/// `a ?? b ?? default` over a parsed payload's properties: the first that
/// is neither missing nor `null`.
fn nullish(parsed: &Value, keys: &[&str], default: &str) -> JsText {
    keys.iter()
        .filter_map(|k| parsed.get(*k))
        .find(|v| !v.is_null())
        .map_or_else(|| JsText::plain(default), JsText::of)
}

/// Why the microphone didn't start (`getUserMedia` / the worklet's
/// rejection).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureError {
    /// `NotAllowedError`: the OS refused the microphone.
    Denied,
    /// `NotFoundError`: no input device.
    NoDevice,
    /// Anything else, with its message.
    Failed(String),
}

impl CaptureError {
    /// The error the mic's title shows (useVoice.ts:437).
    pub fn message(&self) -> &str {
        match self {
            CaptureError::Denied => PERMISSION_DENIED,
            CaptureError::NoDevice => NO_DEVICE,
            CaptureError::Failed(m) => m,
        }
    }
}

/// One event the stream's `EventSource` dispatches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamEvent {
    /// The native `open` (no listener: the hook waits for `ready`).
    Open,
    /// A `MessageEvent`: an `event:` frame's name and data (`ready`,
    /// `message`, `error`, `close`).
    Message { event_type: String, data: String },
    /// The native `error` (a failed or dropped connection): no data.
    Error,
}

/// What the hook does, for the host to run in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceOut {
    /// `new EventSource(url)`; its events go to [`Voice::stream_event`]
    /// with `session_id`.
    OpenStream { session_id: String, url: String },
    /// `getUserMedia({ audio: { echoCancellation, noiseSuppression,
    /// autoGainControl, channelCount: 1 } })` and the worklet; its chunks
    /// go to [`Voice::audio`]. When it resolves, the host keeps it only
    /// while [`Voice::capture_live`] (else stops its tracks); a rejection
    /// goes to [`Voice::capture_failed`].
    StartCapture { session_id: String },
    /// `stop()`'s `workletNode.disconnect()` and `track.stop()`: the
    /// microphone stops (its chunks still queued may arrive).
    StopCapture,
    /// `cleanup()`'s capture half: the worklet's port closed, the context
    /// closed, the tracks stopped (nothing more arrives).
    ReleaseCapture,
    /// `eventSource.close()`.
    CloseStream,
    /// `POST /api/voice/chunk?id=…` with the bytes
    /// (`application/octet-stream`); its status goes to
    /// [`Voice::chunk_settled`] (`None`: the fetch rejected).
    PostChunk {
        session_id: String,
        url: String,
        bytes: Vec<u8>,
    },
    /// `POST /api/voice/close?id=…`; its status goes to
    /// [`Voice::close_settled`]. With `drain`, only
    /// once this session's chunks have settled, or after
    /// [`VOICE_CLOSE_DRAIN_TIMEOUT_MS`]: a close that overtakes the last one
    /// finalizes without its words.
    PostClose {
        session_id: String,
        url: String,
        drain: bool,
    },
    /// `onTranscript(text, isFinal)`.
    Transcript { text: String, is_final: bool },
}

/// `useVoice`'s state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Voice {
    session_id: Option<String>,
    /// `uploadBuffer` up to `uploadFill`.
    upload: Vec<u8>,
    upstream_ready: bool,
    /// `pendingChunks`: the worklet's chunks before `ready`, each its own
    /// POST at `ready`.
    pending: Vec<Vec<u8>>,
    /// Uploads that failed since the last one that arrived.
    failed_uploads: usize,
    user_stopped: bool,
    discard_transcript: bool,
    listening: bool,
    /// CC 2.1.347: true once the microphone capture is live and wired.
    recording: bool,
    error: Option<JsText>,
    notice: Option<String>,
}

impl Voice {
    // ------------------------------------------------------------ reads

    /// From `start()` until the session ends.
    pub fn listening(&self) -> bool {
        self.listening
    }

    /// CC 2.1.347: true once the microphone is actively recording.
    pub fn recording(&self) -> bool {
        self.recording
    }

    /// True once the user requested stop (still waiting for final transcript).
    pub fn user_stopped(&self) -> bool {
        self.user_stopped
    }

    /// The last error (the mic's `Voice: …` title), until the next start.
    pub fn error(&self) -> Option<&JsText> {
        self.error.as_ref()
    }

    /// CC 2.1.307 / 2.1.309: why dictation stopped by itself, or the
    /// certificate hint; until the next start or a dismiss.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn upstream_ready(&self) -> bool {
        self.upstream_ready
    }

    /// `uploadFill`.
    pub fn upload_fill(&self) -> usize {
        self.upload.len()
    }

    /// The chunks waiting for `ready`.
    pub fn pending_chunks(&self) -> usize {
        self.pending.len()
    }

    /// Whether a microphone that just started belongs to the current
    /// session (useVoice.ts:376 and :394: a session that ended while the
    /// permission prompt was up gets no live mic, and neither does one the
    /// user stopped meanwhile, CC 2.1.347).
    pub fn capture_live(&self, session_id: &str) -> bool {
        self.session_id.as_deref() == Some(session_id) && !self.user_stopped
    }

    // ------------------------------------------------------------ the mic

    /// The mic button's colour (PromptInput.tsx:2618, CC 2.1.347).
    pub fn mic_tone(&self) -> MicTone {
        if self.recording {
            MicTone::Listening
        } else if self.listening {
            MicTone::Starting
        } else if self.error.as_ref().is_some_and(|e| e.truthy) || self.notice.is_some() {
            MicTone::Warn
        } else {
            MicTone::Idle
        }
    }

    /// The mic button's `title` (PromptInput.tsx:2631, CC 2.1.347).
    pub fn mic_title(&self) -> String {
        match (&self.error, &self.notice) {
            (Some(e), _) if e.truthy => format!("Voice: {}", e.text),
            _ if self.recording => "Stop dictation".into(),
            _ if self.listening => "Starting microphone\u{2026} Click to cancel.".into(),
            (_, Some(n)) => format!("{n} Click to dictate again."),
            _ => "Voice dictation".into(),
        }
    }

    /// The footer's self-stop notice (`voice.notice && !voice.listening`,
    /// PromptInput.tsx:2385; the footer ranks it after the send-failed and
    /// hidden-characters notices).
    pub fn footer_notice(&self) -> Option<&str> {
        self.notice.as_deref().filter(|_| !self.listening)
    }

    // ------------------------------------------------------------ inputs

    /// `start()` (useVoice.ts:234) with the session id the renderer made
    /// and the language: the stream opens before the microphone is asked
    /// for. A no-op while a session runs.
    pub fn start(&mut self, session_id: String, lang: &str) -> Vec<VoiceOut> {
        if self.session_id.is_some() {
            return Vec::new();
        }
        self.error = None;
        self.notice = None;
        self.user_stopped = false;
        self.discard_transcript = false;
        self.failed_uploads = 0;
        self.session_id = Some(session_id.clone());
        self.listening = true;
        self.recording = false;
        vec![
            VoiceOut::OpenStream {
                url: stream_url(&session_id, lang),
                session_id: session_id.clone(),
            },
            VoiceOut::StartCapture { session_id },
        ]
    }

    /// CC 2.1.347: the microphone capture is now live for `session_id`.
    pub fn capture_started(&mut self, session_id: &str) {
        if self.session_id.as_deref() == Some(session_id) && self.listening && !self.user_stopped {
            self.recording = true;
        }
    }

    /// CC 2.1.332: stop dictation on an external/self-stop condition
    /// (`Edited`, `MicEnded`, `Hidden`), closing the upstream and surfacing
    /// the self-stop notice.
    pub fn stop_with_notice(&mut self, stop: &SelfStop) -> Vec<VoiceOut> {
        let Some(sid) = self.session_id.clone() else {
            return Vec::new();
        };
        self.discard_transcript = true;
        self.notice = Some(describe_self_stop(stop));
        let mut out = vec![VoiceOut::PostClose {
            url: close_url(&sid),
            session_id: sid,
            drain: false,
        }];
        self.cleanup(&mut out);
        out
    }

    /// `stop(opts)` (useVoice.ts:454). With `discard` (a send took the
    /// dictated text, CC 2.1.311) the upstream is released and everything
    /// torn down now; else the tail audio goes up, the microphone stops,
    /// and the stream stays open for the final transcript and `close`.
    pub fn stop(&mut self, discard: bool) -> Vec<VoiceOut> {
        let Some(sid) = self.session_id.clone() else {
            return Vec::new();
        };
        self.user_stopped = true;
        let mut out = Vec::new();
        if discard {
            self.discard_transcript = true;
            out.push(VoiceOut::PostClose {
                url: close_url(&sid),
                session_id: sid,
                drain: false,
            });
            self.cleanup(&mut out);
            return out;
        }
        if !self.upload.is_empty() {
            out.push(VoiceOut::PostChunk {
                url: chunk_url(&sid),
                session_id: sid.clone(),
                bytes: std::mem::take(&mut self.upload),
            });
        }
        out.push(VoiceOut::StopCapture);
        out.push(VoiceOut::PostClose {
            url: close_url(&sid),
            session_id: sid,
            drain: true,
        });
        out
    }

    /// `dismissNotice()`.
    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    /// The composer unmounted (the hook's unmount cleanup): torn down, no
    /// close POST (the server sees the stream go).
    pub fn unmount(&mut self) -> Vec<VoiceOut> {
        let mut out = Vec::new();
        self.cleanup(&mut out);
        out
    }

    /// An event of the stream opened for `session_id`. A stream the hook
    /// closed dispatches nothing more: one for another session is dropped.
    pub fn stream_event(&mut self, session_id: &str, ev: StreamEvent) -> Vec<VoiceOut> {
        if self.session_id.as_deref() != Some(session_id) {
            return Vec::new();
        }
        match ev {
            StreamEvent::Open => Vec::new(),
            StreamEvent::Error => self.on_error(None),
            StreamEvent::Message { event_type, data } => match event_type.as_str() {
                "ready" => self.on_ready(session_id),
                "message" => self.on_message(&data),
                "error" => self.on_error(Some(&data)),
                "close" => self.on_close(&data),
                _ => Vec::new(),
            },
        }
    }

    /// The `ready` listener (useVoice.ts:270): the upstream is up; the
    /// chunks captured meanwhile go out, one POST each.
    fn on_ready(&mut self, session_id: &str) -> Vec<VoiceOut> {
        self.upstream_ready = true;
        // `flushUpload` skips an empty one.
        std::mem::take(&mut self.pending)
            .into_iter()
            .filter(|bytes| !bytes.is_empty())
            .map(|bytes| VoiceOut::PostChunk {
                session_id: session_id.to_owned(),
                url: chunk_url(session_id),
                bytes,
            })
            .collect()
    }

    /// The `message` listener (useVoice.ts:279): the upstream's JSON.
    fn on_message(&mut self, data: &str) -> Vec<VoiceOut> {
        // A frame that isn't JSON, or `null` (whose `.type` throws), is
        // dropped.
        let Ok(msg) = js::json_parse(data) else {
            return Vec::new();
        };
        if msg.is_null() {
            return Vec::new();
        }
        let ty = msg.get("type").and_then(Value::as_str);
        let transcript = matches!(ty, Some("TranscriptInterim" | "TranscriptText"));
        if self.discard_transcript && transcript {
            return Vec::new();
        }
        match ty {
            Some(t @ ("TranscriptInterim" | "TranscriptText")) => {
                match msg.get("data").filter(|d| js::truthy(d)) {
                    Some(d) => vec![VoiceOut::Transcript {
                        text: js::to_string(Some(d)),
                        is_final: t == "TranscriptText",
                    }],
                    None => Vec::new(),
                }
            }
            Some("TranscriptError") => {
                self.error = Some(nullish(&msg, &["message"], "voice transcription error"));
                Vec::new()
            }
            // `TranscriptEndpoint`: the final text already came. Unknown
            // types are logged and ignored.
            _ => Vec::new(),
        }
    }

    /// The `error` listener (useVoice.ts:315): a proxy `event: error`
    /// frame (`data`), or the native error (none).
    fn on_error(&mut self, data: Option<&str>) -> Vec<VoiceOut> {
        if let Some(data) = data {
            match js::json_parse(data) {
                // `null.kind` throws into the catch.
                Ok(Value::Null) | Err(_) => self.error = Some(JsText::plain("voice error")),
                Ok(parsed) => {
                    if parsed.get("kind").and_then(Value::as_str) == Some("upstream") {
                        // The proxy already ended this session: tear down,
                        // or `start()` stays locked on a dead id.
                        match parsed.get("hint").and_then(Value::as_str) {
                            // CC 2.1.309: the certificate hint goes in the
                            // notice slot.
                            Some(hint) if !hint.is_empty() => self.notice = Some(hint.to_owned()),
                            _ => self.error = Some(nullish(&parsed, &["message"], "voice error")),
                        }
                        let mut out = Vec::new();
                        self.cleanup(&mut out);
                        return out;
                    }
                    // No session was opened for this stream, so there is
                    // nothing to record for.
                    let kind = parsed.get("kind").and_then(Value::as_str);
                    if kind == Some("no-auth") {
                        self.notice = Some(NO_ACCOUNT.to_owned());
                    } else {
                        self.error = Some(nullish(&parsed, &["message", "kind"], "voice error"));
                    }
                    if kind == Some("open-failed") {
                        let why = self.error.as_ref().map_or("", |e| e.text.as_str());
                        let why = clean_reason(Some(why)).unwrap_or_default();
                        self.notice = Some(format!("Dictation couldn't start: {why}."));
                    }
                    if matches!(kind, Some("no-auth" | "open-failed")) {
                        let mut out = Vec::new();
                        self.cleanup(&mut out);
                        return out;
                    }
                }
            }
        }
        if !self.upstream_ready && self.error.is_none() {
            self.error = Some(JsText::plain("voice connection failed"));
        }
        Vec::new()
    }

    /// The `close` listener (useVoice.ts:351): the upstream finalized.
    fn on_close(&mut self, data: &str) -> Vec<VoiceOut> {
        let (code, reason) = parse_close_frame(Some(data));
        self.end_on_its_own(&SelfStop::Close { code, reason })
    }

    /// `endOnItsOwn` (useVoice.ts:200): the notice when the user didn't
    /// stop, then the teardown.
    fn end_on_its_own(&mut self, stop: &SelfStop) -> Vec<VoiceOut> {
        if self.session_id.is_some() && !self.user_stopped {
            self.notice = Some(describe_self_stop(stop));
        }
        let mut out = Vec::new();
        self.cleanup(&mut out);
        out
    }

    /// The worklet's chunk (`port.onmessage`, useVoice.ts:399): kept until
    /// `ready`, then batched into 6,400-byte POSTs.
    pub fn audio(&mut self, chunk: &[u8]) -> Vec<VoiceOut> {
        let mut out = Vec::new();
        let Some(sid) = self.session_id.clone() else {
            return out;
        };
        if !self.user_stopped {
            self.recording = true;
        }
        if !self.upstream_ready {
            if self.pending.len() >= MAX_PENDING_CHUNKS {
                return self.stop_with_notice(&SelfStop::Unsent);
            }
            self.pending.push(chunk.to_vec());
            return out;
        }
        let mut rest = chunk;
        while !rest.is_empty() {
            let take = (UPLOAD_BATCH_BYTES - self.upload.len()).min(rest.len());
            self.upload.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if self.upload.len() >= UPLOAD_BATCH_BYTES {
                out.push(VoiceOut::PostChunk {
                    session_id: sid.clone(),
                    url: chunk_url(&sid),
                    bytes: std::mem::take(&mut self.upload),
                });
            }
        }
        out
    }

    /// A chunk POST settled (`flushUpload`, useVoice.ts:223): a 410 for
    /// the current session means the upstream is gone (a straggler from an
    /// earlier session changes nothing). The audio of a failed fetch is lost,
    /// and dictation goes on with the next chunk, until
    /// [`MAX_FAILED_UPLOADS`] in a row failed.
    pub fn chunk_settled(&mut self, session_id: &str, status: Option<u16>) -> Vec<VoiceOut> {
        if self.session_id.as_deref() != Some(session_id) {
            return Vec::new();
        }
        match status {
            Some(410) => return self.end_on_its_own(&SelfStop::Gone),
            Some(200..300) => self.failed_uploads = 0,
            _ => self.failed_uploads += 1,
        }
        if self.failed_uploads >= MAX_FAILED_UPLOADS {
            return self.stop_with_notice(&SelfStop::Unsent);
        }
        Vec::new()
    }

    /// The close POST settled. Refused (410: the server has no such session)
    /// or not delivered, no last words will come, so the session ends here.
    pub fn close_settled(&mut self, session_id: &str, status: Option<u16>) -> Vec<VoiceOut> {
        let mut out = Vec::new();
        if self.session_id.as_deref() == Some(session_id)
            && !status.is_some_and(|s| (200..300).contains(&s))
        {
            self.cleanup(&mut out);
        }
        out
    }

    /// The microphone failed to start (useVoice.ts:431): unless that
    /// session already ended, the error, the close POST that releases the
    /// upstream, and the teardown.
    pub fn capture_failed(&mut self, session_id: &str, err: &CaptureError) -> Vec<VoiceOut> {
        if self.session_id.as_deref() != Some(session_id) {
            return Vec::new();
        }
        self.error = Some(JsText::plain(err.message()));
        let mut out = vec![VoiceOut::PostClose {
            session_id: session_id.to_owned(),
            url: close_url(session_id),
            drain: false,
        }];
        self.cleanup(&mut out);
        out
    }

    /// `cleanup()` (useVoice.ts:167): the capture, then the stream; the
    /// session's state reset, `listening` off. The error and notice stay.
    fn cleanup(&mut self, out: &mut Vec<VoiceOut>) {
        out.push(VoiceOut::ReleaseCapture);
        out.push(VoiceOut::CloseStream);
        self.session_id = None;
        self.upload.clear();
        self.upstream_ready = false;
        self.pending.clear();
        self.listening = false;
        self.recording = false;
    }
}

/// The mic button's colour (PromptInput.tsx:2618, CC 2.1.347).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicTone {
    /// `bg-red-500/90 text-white animate-pulse` (actively recording).
    Listening,
    /// CC 2.1.347: `text-[var(--foreground)] bg-[var(--panel)]` (acquiring mic).
    Starting,
    /// An error or a notice: `text-amber-500`.
    Warn,
    /// `text-[var(--muted)]`.
    Idle,
}

// ------------------------------------------------------------ the join

/// PromptInput's `baseRef` (PromptInput.tsx:795): the text the dictation
/// joins onto. `interimRef` is only ever written in the TS, so it isn't
/// kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dictation {
    base: String,
}

impl Dictation {
    /// `toggleVoice`'s start (`baseRef = value`), and the failed send's
    /// restore (:1230).
    pub fn seed(&mut self, value: &str) {
        self.base = value.to_owned();
    }

    /// `stopDictationForSend`'s reset (`baseRef = ""`).
    pub fn clear(&mut self) {
        self.base.clear();
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// CC 2.1.340: append pasted `[Image #N]` tokens onto `baseRef` while
    /// dictating so the next transcript does not overwrite them.
    pub fn append_tokens(&mut self, tokens: &str) {
        let t = tokens.trim_end();
        if t.is_empty() {
            return;
        }
        if !self.base.is_empty() {
            self.base.push(' ');
        }
        self.base.push_str(t);
    }

    /// The box's text for a transcript (the hook's callback, :796): a
    /// final one is joined on with a space (the start trimmed) and becomes
    /// the base; an interim one shows after the base and a space, the base
    /// unchanged. Typing during dictation is overwritten by the next
    /// transcript (the base is the text at the start).
    pub fn transcript(&mut self, text: &str, is_final: bool) -> String {
        if is_final {
            let joined = format!("{} {text}", self.base);
            let next = joined.trim_start_matches(js::is_whitespace).to_owned();
            self.base = next.clone();
            next
        } else if self.base.is_empty() {
            text.to_owned()
        } else {
            format!("{} {text}", self.base)
        }
    }
}

#[cfg(test)]
mod tests;
