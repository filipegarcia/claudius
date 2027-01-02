//! Voice dictation in the composer (U07c3) in a headless GPUI window over
//! the fixture target, a fake voice link and the fake microphone (no
//! device is ever opened): the mic button shows only with voice, idle /
//! listening (red, pulsing) / amber after an error or a self-stop; the
//! click opens the stream then asks for the microphone; the audio goes up
//! in 6,400-byte batches once the upstream is ready; the transcript joins
//! the typed text in the box and the editor and is saved as typing; a
//! second click stops the microphone and keeps the stream for the final
//! transcript; Enter stops dictation before the text leaves and drops what
//! still arrives (CC 2.1.311); the self-stop notice and its dismiss (CC
//! 2.1.307); a refused microphone; a capture granted after its session
//! ended is released. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::view::{AudioSource, FakeAudio, MicLook, VoiceLink, VoiceStream, mic_look};
use claudius_composer::voice::{
    CaptureError, MicTone, SelfStop, StreamEvent, VOICE_HIDDEN_STOP_MS, describe_self_stop,
};
use claudius_composer::{ComposerTarget, ComposerView, SessionCall};
use claudius_gpui_theme::ThemeName;
use claudius_theme::{Rgba, Theme, color, tailwind};
use futures::channel::{mpsc, oneshot};
use gpui::{
    Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, WindowVisibility, px,
    size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const S1: &str = "voice-s1";

/// The voice routes as the page would reach them: the event sources the
/// composer opened (the test plays their events) and the POSTs it made.
#[derive(Default)]
struct Link {
    posts: Mutex<Vec<(String, Option<Vec<u8>>)>>,
    streams: Mutex<Vec<Stream>>,
    /// What a chunk POST answers (`None`: 200).
    chunk_status: Mutex<Option<u16>>,
    /// Set: chunk POSTs wait here to be answered.
    hold_chunks: AtomicBool,
    held: Mutex<Vec<oneshot::Sender<Option<u16>>>>,
}

struct Stream {
    url: String,
    tx: mpsc::UnboundedSender<StreamEvent>,
    closed: Arc<AtomicBool>,
}

impl VoiceLink for Link {
    fn event_source(&self, url: &str) -> VoiceStream {
        let (tx, rx) = mpsc::unbounded();
        let closed = Arc::new(AtomicBool::new(false));
        let flag = closed.clone();
        self.streams.lock().unwrap().push(Stream {
            url: url.into(),
            tx,
            closed,
        });
        VoiceStream::new(rx, move || flag.store(true, Ordering::SeqCst))
    }

    fn post(&self, url: &str, body: Option<Vec<u8>>) -> oneshot::Receiver<Option<u16>> {
        let status = match *self.chunk_status.lock().unwrap() {
            Some(s) if body.is_some() => s,
            _ => 200,
        };
        let hold = body.is_some() && self.hold_chunks.load(Ordering::SeqCst);
        self.posts.lock().unwrap().push((url.into(), body));
        let (tx, rx) = oneshot::channel();
        if hold {
            self.held.lock().unwrap().push(tx);
            return rx;
        }
        let _ = tx.send(Some(status));
        rx
    }
}

impl Link {
    fn posts(&self) -> Vec<(String, Option<Vec<u8>>)> {
        self.posts.lock().unwrap().clone()
    }

    fn urls(&self) -> Vec<String> {
        self.posts().into_iter().map(|(u, _)| u).collect()
    }

    /// The last stream's url.
    fn stream_url(&self) -> String {
        self.streams
            .lock()
            .unwrap()
            .last()
            .expect("a stream")
            .url
            .clone()
    }

    /// The dictation session id (the last stream's `id=`).
    fn sid(&self) -> String {
        let url = self.stream_url();
        let id = url
            .split_once("id=")
            .and_then(|(_, rest)| rest.split('&').next())
            .expect("an id");
        id.to_owned()
    }

    fn closed(&self) -> bool {
        self.streams
            .lock()
            .unwrap()
            .last()
            .expect("a stream")
            .closed
            .load(Ordering::SeqCst)
    }

    /// Plays `ev` on the last stream; false when the composer closed it.
    fn emit(&self, ev: StreamEvent) -> bool {
        self.streams
            .lock()
            .unwrap()
            .last()
            .expect("a stream")
            .tx
            .unbounded_send(ev)
            .is_ok()
    }
}

fn frame(event_type: &str, data: &str) -> StreamEvent {
    StreamEvent::Message {
        event_type: event_type.into(),
        data: data.into(),
    }
}

fn ready() -> StreamEvent {
    frame("ready", "")
}

fn said(ty: &str, text: &str) -> StreamEvent {
    frame("message", &json!({"type": ty, "data": text}).to_string())
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

struct Rig {
    fx: Arc<FixtureComposer>,
    link: Arc<Link>,
    audio: FakeAudio,
}

/// The composer bound to `S1`, with voice over `audio` when `voice`.
fn open(
    app: &mut TestAppContext,
    audio: FakeAudio,
    voice: bool,
) -> (Entity<ComposerView>, &mut VisualTestContext, Rig) {
    let fx = FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None);
    let link = Arc::new(Link::default());
    let target: Arc<dyn ComposerTarget> = fx.clone();
    let (view, cx) =
        app.add_window_view(|window, cx| ComposerView::new(target, ThemeName::Dark, window, cx));
    cx.simulate_resize(size(px(900.), px(600.)));
    if voice {
        let l: Arc<dyn VoiceLink> = link.clone();
        let a: Arc<dyn AudioSource> = Arc::new(audio.clone());
        view.update(cx, |v, cx| v.set_voice(l, a, "en-GB", cx));
    }
    view.update_in(cx, |v, window, cx| v.set_session(Some(S1), window, cx));
    settle(cx);
    (view, cx, Rig { fx, link, audio })
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn emit(cx: &mut VisualTestContext, rig: &Rig, ev: StreamEvent) {
    assert!(rig.link.emit(ev), "the stream is open");
    settle(cx);
}

fn box_text(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).model().value().to_owned())
}

fn editor_text(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).editor().read(cx).value().to_string())
}

fn title(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).model().voice().mic_title())
}

fn tone(cx: &mut VisualTestContext) -> &'static str {
    let tones = [
        ("composer-mic-idle", "idle"),
        ("composer-mic-starting", "starting"),
        ("composer-mic-listening", "listening"),
        ("composer-mic-warn", "warn"),
    ];
    let on: Vec<&str> = tones
        .iter()
        .filter(|(sel, _)| cx.debug_bounds(sel).is_some())
        .map(|(_, t)| *t)
        .collect();
    assert_eq!(on.len(), 1, "one tone drawn: {on:?}");
    on[0]
}

fn sends(rig: &Rig) -> Vec<String> {
    rig.fx
        .calls()
        .into_iter()
        .filter_map(|(_, c)| match c {
            SessionCall::Send { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

/// Clicked the mic and the upstream is ready.
fn dictating(cx: &mut VisualTestContext, rig: &Rig) {
    click(cx, "composer-mic");
    emit(cx, rig, ready());
}

#[test]
fn the_mic_looks_idle_listening_and_amber_as_the_ts_classes_say() {
    // PromptInput.tsx:2273-2280.
    let t = Theme::of(ThemeName::Dark);
    let listening = mic_look(MicTone::Listening, &t);
    assert_eq!(
        listening,
        MicLook {
            background: Some(color::with_opacity(
                tailwind::color("red-500").unwrap(),
                90.0
            )),
            foreground: Rgba::from_rgb8(255, 255, 255),
            hover: None,
            pulse: true,
            icon: "MicOff",
        }
    );
    let warn = mic_look(MicTone::Warn, &t);
    assert_eq!(warn.foreground, tailwind::color("amber-500").unwrap());
    assert_eq!(warn.hover, Some(t.palette.panel));
    assert_eq!(
        (warn.background, warn.pulse, warn.icon),
        (None, false, "Mic")
    );
    for name in [ThemeName::Dark, ThemeName::Light] {
        let t = Theme::of(name);
        let idle = mic_look(MicTone::Idle, &t);
        assert_eq!(idle.foreground, t.palette.muted);
        assert_eq!(idle.hover, Some(t.palette.panel));
        assert_eq!(
            (idle.background, idle.pulse, idle.icon),
            (None, false, "Mic")
        );
    }
}

#[test]
fn the_mic_shows_only_with_voice() {
    // `voice.supported &&` (PromptInput.tsx:2249).
    let mut app = app();
    let (view, cx, _rig) = open(&mut app, FakeAudio::new(), false);
    assert!(!drawn(cx, "composer-mic"));
    assert!(!cx.update(|_, cx| view.read(cx).voice_supported()));
    let mut app2 = self::app();
    let (view, cx, _rig) = open(&mut app2, FakeAudio::new(), true);
    assert!(drawn(cx, "composer-mic"));
    assert!(cx.update(|_, cx| view.read(cx).voice_supported()));
    assert_eq!(tone(cx), "idle");
    assert_eq!(title(&view, cx), "Voice dictation");
}

#[test]
fn a_click_opens_the_stream_then_the_mic_and_turns_it_red_and_pulsing() {
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    click(cx, "composer-mic");
    let sid = rig.link.sid();
    assert_eq!(sid.len(), 32, "a UUID without its dashes: {sid}");
    assert!(sid.chars().all(|c| c.is_ascii_hexdigit()));
    // `navigator.language.split("-")[0]`.
    assert_eq!(
        rig.link.stream_url(),
        format!("/api/voice/stream?id={sid}&lang=en")
    );
    assert_eq!(rig.audio.starts(), 1);
    assert!(rig.audio.live());
    assert!(cx.update(|_, cx| view.read(cx).capture_held()));
    assert_eq!(tone(cx), "listening");
    assert!(drawn(cx, "composer-mic-pulse"));
    assert_eq!(title(&view, cx), "Stop dictation");
}

#[test]
fn audio_waits_for_ready_then_goes_up_in_6400_byte_batches() {
    // useVoice.ts:270 (the buffered chunks at ready, each its own POST) and
    // :352 (6,400-byte batches after).
    let mut app = app();
    let (_view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    click(cx, "composer-mic");
    let sid = rig.link.sid();
    assert!(rig.audio.speak(&[1; 1600]));
    assert!(rig.audio.speak(&[2; 1600]));
    settle(cx);
    assert!(rig.link.posts().is_empty(), "nothing before ready");
    emit(cx, &rig, ready());
    let chunk = format!("/api/voice/chunk?id={sid}");
    let posts = rig.link.posts();
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[0], (chunk.clone(), Some(vec![1; 1600])));
    assert_eq!(posts[1], (chunk.clone(), Some(vec![2; 1600])));
    for _ in 0..4 {
        assert!(rig.audio.speak(&[3; 1600]));
    }
    settle(cx);
    let posts = rig.link.posts();
    assert_eq!(posts.len(), 3);
    assert_eq!(posts[2], (chunk, Some(vec![3; 6400])));
}

#[test]
fn the_transcript_joins_the_typed_text_and_is_saved_as_typing() {
    // PromptInput.tsx:796-813: the box's text at the click is the base;
    // dictation flags typing, so the debounced draft save follows.
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    cx.simulate_input("note");
    settle(cx);
    dictating(cx, &rig);
    emit(cx, &rig, said("TranscriptInterim", "hel"));
    assert_eq!(box_text(&view, cx), "note hel");
    assert_eq!(editor_text(&view, cx), "note hel");
    emit(cx, &rig, said("TranscriptText", "hello"));
    assert_eq!(box_text(&view, cx), "note hello");
    assert_eq!(editor_text(&view, cx), "note hello");
    let caret = cx.update(|_, cx| view.read(cx).editor().read(cx).cursor());
    assert_eq!(caret, "note hello".len());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    settle(cx);
    assert_eq!(
        rig.fx.draft(S1),
        Some(json!({"text": "note hello", "images": []}))
    );
}

#[test]
fn a_second_click_stops_the_mic_and_waits_for_the_final_transcript() {
    // useVoice.ts:454: the tail flushed, `track.stop()`, the close POST; the
    // stream stays until the upstream's close.
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    dictating(cx, &rig);
    let sid = rig.link.sid();
    assert!(rig.audio.speak(&[7; 1600]));
    settle(cx);
    click(cx, "composer-mic");
    assert!(rig.audio.stopped());
    assert_eq!(
        rig.link.urls(),
        vec![
            format!("/api/voice/chunk?id={sid}"),
            format!("/api/voice/close?id={sid}"),
        ]
    );
    assert!(!rig.link.closed());
    assert_eq!(tone(cx), "listening");
    emit(cx, &rig, said("TranscriptText", "the end"));
    assert_eq!(box_text(&view, cx), "the end");
    emit(cx, &rig, frame("close", r#"{"code":1000}"#));
    assert!(rig.link.closed());
    assert!(!rig.audio.live());
    assert_eq!(tone(cx), "idle");
    assert!(!drawn(cx, "composer-voice-stop-notice"));
}

#[test]
fn enter_stops_dictation_before_the_text_leaves_and_drops_the_rest() {
    // CC 2.1.335: Send while dictating holds until dictation finishes, keeping
    // trailing words, then dispatches on close.
    claudius_a11y::probe::enable();
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    dictating(cx, &rig);
    let sid = rig.link.sid();
    emit(cx, &rig, said("TranscriptText", "ship it"));
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert!(sends(&rig).is_empty(), "held while waiting for tail");
    assert!(drawn(cx, "composer-voice-send-held"));
    // Send says so and can't be pressed again (GF104).
    let send = |cx: &mut VisualTestContext| {
        let n = cx.update(|window, _| claudius_a11y::probe::find(window, "composer-send"));
        let n = n.expect("the Send button");
        (n.name().map(str::to_owned), n.clickable())
    };
    let waiting = claudius_composer::view::SEND_HELD_TITLE.to_owned();
    assert_eq!(send(cx), (Some(waiting), false));
    assert_eq!(rig.link.urls(), vec![format!("/api/voice/close?id={sid}")]);
    // Trailing word lands before close.
    emit(cx, &rig, said("TranscriptText", "now"));
    emit(cx, &rig, frame("close", r#"{"code":1000}"#));
    assert_eq!(sends(&rig), vec!["ship it now".to_owned()]);
    assert!(rig.link.closed(), "the stream closes with the send");
    assert!(!rig.audio.live(), "the mic is released with the send");
    assert!(!cx.update(|_, cx| view.read(cx).voice_stream_open()));
    assert_eq!(tone(cx), "idle");
    // What the upstream still had has nowhere to go.
    assert!(!rig.link.emit(said("TranscriptText", "late")));
    settle(cx);
    assert_eq!(box_text(&view, cx), "");
    assert_eq!(editor_text(&view, cx), "");
}

#[test]
fn a_self_stop_shows_the_notice_until_dismissed() {
    // CC 2.1.307: an upstream close the user didn't ask for; the mic turns
    // amber carrying the notice in its title; "· dismiss" clears both.
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    dictating(cx, &rig);
    emit(cx, &rig, said("TranscriptText", "kept"));
    emit(
        cx,
        &rig,
        frame("close", r#"{"code":1011,"reason":"idle timeout"}"#),
    );
    assert!(drawn(cx, "composer-voice-stop-notice"));
    assert_eq!(tone(cx), "warn");
    let notice = cx
        .update(|_, cx| {
            view.read(cx)
                .model()
                .voice()
                .footer_notice()
                .map(str::to_owned)
        })
        .expect("a notice");
    assert!(notice.contains("idle timeout"), "{notice}");
    assert_eq!(
        title(&view, cx),
        format!("{notice} Click to dictate again.")
    );
    assert_eq!(box_text(&view, cx), "kept");
    assert!(!rig.audio.live());
    click(cx, "composer-voice-stop-notice-dismiss");
    assert!(!drawn(cx, "composer-voice-stop-notice"));
    assert_eq!(tone(cx), "idle");
}

#[test]
fn a_send_clears_the_self_stop_notice() {
    // PromptInput.tsx:1033.
    let mut app = app();
    let (_view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    dictating(cx, &rig);
    emit(cx, &rig, said("TranscriptText", "kept"));
    emit(cx, &rig, frame("close", r#"{"code":1006}"#));
    assert!(drawn(cx, "composer-voice-stop-notice"));
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(sends(&rig), vec!["kept".to_owned()]);
    assert!(!drawn(cx, "composer-voice-stop-notice"));
}

#[test]
fn a_chunk_answered_410_ends_dictation_with_the_notice() {
    // flushUpload (useVoice.ts:223): the upstream is gone (CC 2.1.307's
    // "the transcription session ended").
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    dictating(cx, &rig);
    emit(cx, &rig, said("TranscriptText", "kept"));
    *rig.link.chunk_status.lock().unwrap() = Some(410);
    for _ in 0..4 {
        assert!(rig.audio.speak(&[5; 1600]));
    }
    settle(cx);
    assert!(rig.link.closed());
    assert!(!rig.audio.live());
    assert_eq!(tone(cx), "warn");
    let notice = cx
        .update(|_, cx| {
            view.read(cx)
                .model()
                .voice()
                .footer_notice()
                .map(str::to_owned)
        })
        .expect("a notice");
    assert!(notice.contains("session ended"), "{notice}");
    assert_eq!(box_text(&view, cx), "kept");
}

#[test]
fn a_refused_microphone_turns_the_mic_amber_with_the_error() {
    // useVoice.ts:427: the error in the title, the upstream released.
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::refusing(CaptureError::Denied), true);
    click(cx, "composer-mic");
    let sid = rig.link.sid();
    assert_eq!(tone(cx), "warn");
    let t = title(&view, cx);
    assert!(t.starts_with("Voice: "), "{t}");
    assert!(
        rig.link
            .urls()
            .contains(&format!("/api/voice/close?id={sid}"))
    );
    assert!(rig.link.closed());
    assert!(!drawn(cx, "composer-voice-stop-notice"));
}

#[test]
fn a_capture_granted_after_its_session_ended_is_released() {
    // useVoice.ts:392: the session ended while the OS asked.
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::holding(), true);
    click(cx, "composer-mic");
    assert_eq!(rig.audio.starts(), 1);
    emit(cx, &rig, frame("close", r#"{"code":1006}"#));
    rig.audio.grant();
    settle(cx);
    assert!(!rig.audio.live());
    assert!(!cx.update(|_, cx| view.read(cx).capture_held()));
    assert!(!rig.audio.speak(&[1; 1600]));
}

/// GF599: Send while the button says "Starting microphone…" gives the start
/// up, and nothing is uploaded.
#[test]
fn a_send_while_the_mic_starts_gives_the_start_up() {
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::holding(), true);
    cx.simulate_input("hello");
    settle(cx);
    click(cx, "composer-mic");
    assert_eq!(rig.audio.starts(), 1);
    emit(cx, &rig, ready());
    view.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
    rig.audio.grant();
    settle(cx);
    assert!(!rig.audio.live());
    assert!(!cx.update(|_, cx| view.read(cx).capture_held()));
    assert!(!rig.audio.speak(&[1; 6400]));
    settle(cx);
    assert!(!rig.link.urls().iter().any(|u| u.contains("/chunk")));
}

#[test]
fn leaving_the_chat_page_releases_the_mic() {
    // useVoice.ts:497: the unmount cleanup (U07n's remount).
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    view.update_in(cx, |v, window, cx| v.set_page(Some("ws"), window, cx));
    settle(cx);
    dictating(cx, &rig);
    assert!(rig.audio.live());
    view.update_in(cx, |v, window, cx| v.set_page(None, window, cx));
    settle(cx);
    assert!(!rig.audio.live());
    assert!(rig.link.closed());
    assert!(!rig.link.urls().iter().any(|u| u.contains("/close")));
}

#[test]
fn the_mic_and_the_self_stop_notice_are_named_for_a_screen_reader() {
    // U22g: the mic is an icon button named by its `title`
    // (PromptInput.tsx:2258-2266) and described by the footer's notice
    // while it shows (`aria-describedby`, :2267-2271); the notice is a
    // `role="status"` (:2396) with a "· dismiss" button (:2403-2411).
    use claudius_a11y::{Live, Role, probe};
    use gpui::Focusable as _;
    probe::enable();
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    let node = |cx: &mut VisualTestContext, id: &str| {
        cx.update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} is probed"))
    };
    let mic = node(cx, "composer-mic");
    assert_eq!(mic.role(), Some(Role::Button));
    assert_eq!(mic.name(), Some("Voice dictation"));
    assert_eq!(mic.description(), None);
    assert!(mic.focusable() && mic.clickable() && mic.in_tree());
    assert!(cx.update(|window, _| probe::find(window, "composer-voice-stop-notice").is_none()));
    // Listening (the button pulses: the node is the same one).
    dictating(cx, &rig);
    let mic = node(cx, "composer-mic");
    assert_eq!(mic.name(), Some("Stop dictation"));
    assert_eq!(mic.description(), None);
    assert!(
        cx.update(|window, cx| view.read(cx).focus_handle(cx).is_focused(window)),
        "a click on the mic leaves the focus in the box"
    );
    // A self-stop: the notice, and the mic carries it.
    emit(cx, &rig, said("TranscriptText", "kept"));
    emit(
        cx,
        &rig,
        frame("close", r#"{"code":1011,"reason":"idle timeout"}"#),
    );
    let notice = cx
        .update(|_, cx| {
            view.read(cx)
                .model()
                .voice()
                .footer_notice()
                .map(str::to_owned)
        })
        .expect("a notice");
    let mic = node(cx, "composer-mic");
    assert_eq!(
        mic.name(),
        Some(format!("{notice} Click to dictate again.").as_str())
    );
    assert_eq!(mic.description(), Some(notice.as_str()));
    let status = node(cx, "composer-voice-stop-notice");
    assert_eq!(status.role(), Some(Role::Status));
    assert_eq!(status.live(), Some(Live::Polite));
    assert_eq!(status.value(), Some(notice.as_str()));
    assert!(!status.focusable());
    let dismiss = node(cx, "composer-voice-stop-notice-dismiss");
    assert_eq!(dismiss.role(), Some(Role::Button));
    assert_eq!(dismiss.name(), Some("\u{b7} dismiss"));
    assert_eq!(dismiss.description(), Some("Dismiss"));
    assert!(dismiss.focusable() && dismiss.clickable());
    // Dismissed: the status goes, and the mic is plain again.
    click(cx, "composer-voice-stop-notice-dismiss");
    assert!(cx.update(|window, _| probe::find(window, "composer-voice-stop-notice").is_none()));
    let mic = node(cx, "composer-mic");
    assert_eq!(mic.name(), Some("Voice dictation"));
    assert_eq!(mic.description(), None);
    // A failed send's notice takes the footer before the self-stop's
    // (PromptInput.tsx:2375 over :2396): the mic isn't described by a
    // notice the footer doesn't show (:2267-2271).
    view.update_in(cx, |v, window, cx| {
        v.set_session(None, window, cx);
        v.inject("nowhere to go", window, cx);
        v.submit(window, cx);
    });
    settle(cx);
    dictating(cx, &rig);
    emit(
        cx,
        &rig,
        frame("close", r#"{"code":1011,"reason":"idle timeout"}"#),
    );
    assert!(cx.update(|_, cx| {
        let m = view.read(cx).model();
        m.voice().footer_notice().is_some() && m.send_failed_notice().is_some()
    }));
    assert!(drawn(cx, "composer-send-failed-notice"));
    assert!(!drawn(cx, "composer-voice-stop-notice"));
    assert_eq!(node(cx, "composer-mic").description(), None);
}

#[test]
fn the_close_waits_for_the_audio_still_uploading() {
    // `createUploadTracker` (CC 2.1.335), from the mic button and from Send;
    // the pieces go up one by one, in the order they were captured.
    for send in [false, true] {
        for answered in [true, false] {
            let mut app = app();
            let (_view, cx, rig) = open(&mut app, FakeAudio::new(), true);
            dictating(cx, &rig);
            emit(cx, &rig, said("TranscriptText", "ship it"));
            rig.link.hold_chunks.store(true, Ordering::SeqCst);
            assert!(rig.audio.speak(&[7; 6400]));
            assert!(rig.audio.speak(&[8; 1600]));
            settle(cx);
            if send {
                cx.simulate_keystrokes("enter");
                settle(cx);
            } else {
                click(cx, "composer-mic");
            }
            let sizes = |rig: &Rig| -> Vec<Option<usize>> {
                (rig.link.posts().iter())
                    .map(|(_, b)| b.as_ref().map(Vec::len))
                    .collect()
            };
            let what = format!("send {send}, answered {answered}");
            assert_eq!(sizes(&rig), [Some(6400)], "{what}");
            if answered {
                for left in [2, 3] {
                    let tx = rig.link.held.lock().unwrap().remove(0);
                    tx.send(Some(200)).unwrap();
                    settle(cx);
                    assert_eq!(rig.link.posts().len(), left, "{what}");
                }
                assert_eq!(sizes(&rig), [Some(6400), Some(1600), None], "{what}");
            } else {
                cx.executor().advance_clock(Duration::from_millis(1499));
                settle(cx);
                assert_eq!(sizes(&rig), [Some(6400)], "{what}");
                cx.executor().advance_clock(Duration::from_millis(1));
                settle(cx);
                assert_eq!(sizes(&rig), [Some(6400), None], "{what}");
            }
        }
    }
}

/// Hides or shows the window; nothing is drawn while it is hidden.
fn show_window(cx: &mut VisualTestContext, visible: bool) {
    cx.simulate_visibility_change(match visible {
        true => WindowVisibility::Visible,
        false => WindowVisibility::Hidden,
    });
    cx.run_until_parked();
}

/// Lets `share` of the time a hidden window may dictate pass.
fn hidden_time(cx: &mut VisualTestContext, share: f64) {
    let ms = VOICE_HIDDEN_STOP_MS * share;
    cx.executor()
        .advance_clock(Duration::from_millis(ms as u64));
    cx.run_until_parked();
}

#[test]
fn dictation_ends_after_thirty_seconds_in_a_hidden_window() {
    let mut app = app();
    let (view, cx, rig) = open(&mut app, FakeAudio::new(), true);
    let held = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.capture_held());
    dictating(cx, &rig);

    // Shown again in time: it goes on.
    show_window(cx, false);
    hidden_time(cx, 0.9);
    show_window(cx, true);
    hidden_time(cx, 2.);
    assert!(held(cx));

    // Hidden for all of it: the microphone is released, and the notice says why.
    show_window(cx, false);
    hidden_time(cx, 0.9);
    assert!(held(cx));
    hidden_time(cx, 0.2);
    assert!(!held(cx));
    assert!(rig.link.closed());
    let notice = view.read_with(cx, |v, _| {
        v.model().voice().footer_notice().map(str::to_owned)
    });
    assert_eq!(
        notice.as_deref(),
        Some(describe_self_stop(&SelfStop::Hidden).as_str())
    );

    // Started while hidden, it has its own thirty seconds.
    view.update_in(cx, |v, window, cx| v.toggle_voice(window, cx));
    cx.run_until_parked();
    assert!(held(cx));
    hidden_time(cx, 0.9);
    assert!(held(cx));
    hidden_time(cx, 0.2);
    assert!(!held(cx));
}

/// GF281: the loader turns until the microphone is there.
#[test]
fn a_starting_microphones_loader_turns() {
    let mut app = app();
    let (_, cx, rig) = open(&mut app, FakeAudio::holding(), true);
    assert!(!drawn(cx, "composer-mic-spin"));
    click(cx, "composer-mic");
    assert_eq!(tone(cx), "starting");
    assert!(drawn(cx, "composer-mic-spin"));
    rig.audio.grant();
    emit(cx, &rig, ready());
    assert!(!drawn(cx, "composer-mic-spin"));
}

/// GF12: a system the app can't record on says so where the mic button would
/// be; one with a microphone shows the button.
#[test]
fn a_system_without_dictation_says_so_in_place_of_the_button() {
    claudius_a11y::probe::enable();
    let mut app = app();
    let (view, cx, _rig) = open(&mut app, FakeAudio::new(), false);
    assert!(!drawn(cx, "composer-no-dictation"));
    view.update(cx, |v, cx| {
        v.set_no_dictation(Some("No dictation here"), cx)
    });
    settle(cx);
    assert!(drawn(cx, "composer-no-dictation") && !drawn(cx, "composer-mic"));
    let said = cx.update(|window, _| claudius_a11y::probe::find(window, "composer-no-dictation"));
    let said = said.expect("its node");
    assert_eq!(said.node().label(), Some("No dictation here"));
}
