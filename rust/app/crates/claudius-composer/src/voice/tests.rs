//! `useVoice`'s rules (useVoice.ts), the worklet (voice-recorder-worklet.js)
//! and the self-stop notice (voice-stop-notice.ts), each citing its line.

use super::*;

const SID: &str = "0123456789abcdef0123456789abcdef";

fn msg(event_type: &str, data: &str) -> StreamEvent {
    StreamEvent::Message {
        event_type: event_type.into(),
        data: data.into(),
    }
}

/// A session past `start()`, its stream open.
fn started() -> Voice {
    let mut v = Voice::default();
    v.start(SID.into(), "en");
    v
}

/// A session whose upstream said `ready`.
fn ready() -> Voice {
    let mut v = started();
    v.stream_event(SID, msg("ready", r#"{"id":"x"}"#));
    v
}

fn posts(out: &[VoiceOut]) -> Vec<usize> {
    out.iter()
        .filter_map(|o| match o {
            VoiceOut::PostChunk { bytes, .. } => Some(bytes.len()),
            _ => None,
        })
        .collect()
}

fn teardown() -> Vec<VoiceOut> {
    vec![VoiceOut::ReleaseCapture, VoiceOut::CloseStream]
}

// ------------------------------------------------------------ start

#[test]
fn start_opens_the_stream_before_the_microphone() {
    // useVoice.ts:252: the SSE first, so the upstream negotiates while the
    // permission prompt is up; `lang` and the id unencoded (:260).
    let mut v = Voice::default();
    let out = v.start(SID.into(), "pt");
    assert_eq!(
        out,
        vec![
            VoiceOut::OpenStream {
                session_id: SID.into(),
                url: format!("/api/voice/stream?id={SID}&lang=pt"),
            },
            VoiceOut::StartCapture {
                session_id: SID.into()
            },
        ]
    );
    assert!(v.listening());
    assert_eq!(v.session_id(), Some(SID));
    assert!(!v.upstream_ready());
}

#[test]
fn start_is_a_no_op_while_a_session_runs() {
    // useVoice.ts:235: `if (stateRef.current.sessionId) return`.
    let mut v = started();
    assert!(v.start("other00000".into(), "en").is_empty());
    assert_eq!(v.session_id(), Some(SID));
}

#[test]
fn start_clears_the_last_error_and_notice() {
    // useVoice.ts:236: `setError(null); setNotice(null)`.
    let mut v = started();
    v.stream_event(
        SID,
        msg("message", r#"{"type":"TranscriptError","message":"x"}"#),
    );
    v.stream_event(SID, msg("close", r#"{"code":1000,"reason":""}"#));
    assert!(v.error().is_some());
    assert!(v.notice().is_some());
    v.start("second0000".into(), "en");
    assert_eq!(v.error(), None);
    assert_eq!(v.notice(), None);
}

#[test]
fn the_session_id_is_a_uuid_without_dashes_and_the_language_its_first_subtag() {
    // useVoice.ts:248 and :256.
    assert_eq!(
        session_id_of("0e3c8f9a-1b2c-4d5e-8f90-123456789abc"),
        "0e3c8f9a1b2c4d5e8f90123456789abc"
    );
    assert_eq!(language_of("en-US"), "en");
    assert_eq!(language_of("pt"), "pt");
    assert_eq!(language_of("zh-Hant-TW"), "zh");
    assert_eq!(language_of(""), "en", "no language: en");
    assert_eq!(chunk_url("abc"), "/api/voice/chunk?id=abc");
    assert_eq!(close_url("abc"), "/api/voice/close?id=abc");
}

// ------------------------------------------------------------ batching

#[test]
fn chunks_before_ready_are_buffered_and_each_posted_at_ready() {
    // useVoice.ts:402 (`pendingChunks.push`) and :273 (one `flushUpload`
    // each, not re-batched).
    let mut v = started();
    assert!(v.audio(&[1; 1600]).is_empty());
    assert!(v.audio(&[2; 1600]).is_empty());
    assert_eq!(v.pending_chunks(), 2);
    assert_eq!(v.upload_fill(), 0, "pending chunks skip the batch buffer");
    let out = v.stream_event(SID, msg("ready", "{}"));
    assert_eq!(
        out,
        vec![
            VoiceOut::PostChunk {
                session_id: SID.into(),
                url: format!("/api/voice/chunk?id={SID}"),
                bytes: vec![1; 1600],
            },
            VoiceOut::PostChunk {
                session_id: SID.into(),
                url: format!("/api/voice/chunk?id={SID}"),
                bytes: vec![2; 1600],
            },
        ]
    );
    assert!(v.upstream_ready());
    assert_eq!(v.pending_chunks(), 0);
    // An empty one is skipped (`flushUpload`'s `byteLength === 0`).
    let mut v = started();
    v.audio(&[]);
    assert!(v.stream_event(SID, msg("ready", "{}")).is_empty());
}

#[test]
fn chunks_after_ready_go_up_in_6400_byte_batches() {
    // useVoice.ts:406: four 1,600-byte worklet chunks make one POST; a
    // chunk straddling the boundary splits across two.
    let mut v = ready();
    for _ in 0..3 {
        assert!(v.audio(&[7; 1600]).is_empty());
    }
    assert_eq!(v.upload_fill(), 4800);
    let out = v.audio(&[7; 1600]);
    assert_eq!(posts(&out), vec![UPLOAD_BATCH_BYTES]);
    assert_eq!(v.upload_fill(), 0);
    v.audio(&[1; 6000]);
    let out = v.audio(&(0..1000u32).map(|i| i as u8).collect::<Vec<_>>());
    assert_eq!(posts(&out), vec![6400]);
    let VoiceOut::PostChunk { bytes, .. } = &out[0] else {
        unreachable!()
    };
    assert_eq!(&bytes[..6000], &[1; 6000][..]);
    assert_eq!(
        &bytes[6000..],
        &(0..400u32).map(|i| i as u8).collect::<Vec<_>>()[..]
    );
    assert_eq!(v.upload_fill(), 600);
    // One big chunk makes several POSTs at once.
    let mut v = ready();
    assert_eq!(posts(&v.audio(&[0; 13_000])), vec![6400, 6400]);
    assert_eq!(v.upload_fill(), 200);
}

#[test]
fn audio_without_a_session_is_dropped() {
    // useVoice.ts:400: `if (!stateRef.current.sessionId) return`.
    let mut v = Voice::default();
    assert!(v.audio(&[1; 1600]).is_empty());
    assert_eq!(v.pending_chunks(), 0);
}

// ------------------------------------------------------------ the stream

#[test]
fn interim_and_final_transcripts_reach_the_composer() {
    // useVoice.ts:291 and :294: the whole running text, only when truthy.
    let mut v = ready();
    assert_eq!(
        v.stream_event(
            SID,
            msg("message", r#"{"type":"TranscriptInterim","data":"hel"}"#)
        ),
        vec![VoiceOut::Transcript {
            text: "hel".into(),
            is_final: false
        }]
    );
    assert_eq!(
        v.stream_event(
            SID,
            msg("message", r#"{"type":"TranscriptText","data":"hello"}"#)
        ),
        vec![VoiceOut::Transcript {
            text: "hello".into(),
            is_final: true
        }]
    );
    // Empty or missing data: nothing (`if (msg.data)`).
    for data in [
        r#"{"type":"TranscriptText","data":""}"#,
        r#"{"type":"TranscriptInterim"}"#,
        r#"{"type":"TranscriptText","data":0}"#,
        r#"{"type":"TranscriptText","data":null}"#,
    ] {
        assert!(
            v.stream_event(SID, msg("message", data)).is_empty(),
            "{data}"
        );
    }
    // A truthy non-string prints as JS would (`baseRef + " " + text`).
    assert_eq!(
        v.stream_event(
            SID,
            msg("message", r#"{"type":"TranscriptText","data":12.5}"#)
        ),
        vec![VoiceOut::Transcript {
            text: "12.5".into(),
            is_final: true
        }]
    );
}

#[test]
fn the_endpoint_unknown_types_and_junk_change_nothing() {
    // useVoice.ts:297 (`TranscriptEndpoint`), :305 (unknown), :309 (not
    // JSON), and `null` (whose `.type` throws into the catch).
    let mut v = ready();
    let before = v.clone();
    for data in [
        r#"{"type":"TranscriptEndpoint"}"#,
        r#"{"type":"Mystery","data":"x"}"#,
        "not json",
        "null",
        "\"TranscriptText\"",
        "[1,2]",
    ] {
        assert!(
            v.stream_event(SID, msg("message", data)).is_empty(),
            "{data}"
        );
    }
    assert_eq!(v, before);
}

#[test]
fn a_transcript_error_sets_the_error() {
    // useVoice.ts:302: `msg.message ?? "voice transcription error"`.
    let mut v = ready();
    v.stream_event(
        SID,
        msg(
            "message",
            r#"{"type":"TranscriptError","message":"bad audio"}"#,
        ),
    );
    assert_eq!(v.error().map(|e| e.text.as_str()), Some("bad audio"));
    assert!(v.listening(), "an upstream error message doesn't end it");
    v.stream_event(SID, msg("message", r#"{"type":"TranscriptError"}"#));
    assert_eq!(
        v.error().map(|e| e.text.as_str()),
        Some("voice transcription error")
    );
    v.stream_event(
        SID,
        msg("message", r#"{"type":"TranscriptError","message":null}"#),
    );
    assert_eq!(
        v.error().map(|e| e.text.as_str()),
        Some("voice transcription error")
    );
    // `""` is kept (not nullish) but falsy: the mic shows no error.
    v.stream_event(
        SID,
        msg("message", r#"{"type":"TranscriptError","message":""}"#),
    );
    assert_eq!(
        v.error(),
        Some(&JsText {
            text: String::new(),
            truthy: false
        })
    );
    v.capture_started(SID);
    assert_eq!(v.mic_title(), "Stop dictation");
}

#[test]
fn an_upstream_error_frame_tears_down_with_the_error_or_the_certificate_hint() {
    // useVoice.ts:323: `kind: "upstream"` ends the session (the proxy
    // closed it); a hint (CC 2.1.309) goes in the notice, else the message
    // is the error.
    let mut v = ready();
    let out = v.stream_event(SID, msg("error", r#"{"kind":"upstream","message":"boom"}"#));
    assert_eq!(out, teardown());
    assert!(!v.listening());
    assert_eq!(v.session_id(), None);
    assert_eq!(v.error().map(|e| e.text.as_str()), Some("boom"));
    assert_eq!(v.notice(), None);

    let mut v = ready();
    let out = v.stream_event(
        SID,
        msg(
            "error",
            r#"{"kind":"upstream","message":"self-signed certificate","hint":"Set NODE_EXTRA_CA_CERTS."}"#,
        ),
    );
    assert_eq!(out, teardown());
    assert_eq!(v.notice(), Some("Set NODE_EXTRA_CA_CERTS."));
    assert_eq!(v.error(), None);

    // An empty hint is no hint; no message is "voice error".
    let mut v = ready();
    v.stream_event(SID, msg("error", r#"{"kind":"upstream","hint":""}"#));
    assert_eq!(v.error().map(|e| e.text.as_str()), Some("voice error"));
    assert_eq!(v.notice(), None);
}

#[test]
fn another_error_frame_sets_the_error_and_keeps_the_session() {
    // useVoice.ts:339: `parsed.message ?? parsed.kind ?? "voice error"`;
    // no teardown.
    let mut v = started();
    assert!(
        v.stream_event(SID, msg("error", r#"{"kind":"busy"}"#))
            .is_empty()
    );
    assert_eq!(v.error().map(|e| e.text.as_str()), Some("busy"));
    assert!(v.listening());
    assert_eq!(v.session_id(), Some(SID));
    for data in ["{}", "7", "\"x\""] {
        v.stream_event(SID, msg("error", data));
        assert_eq!(
            v.error().map(|e| e.text.as_str()),
            Some("voice error"),
            "{data}"
        );
    }
    // Not JSON, or `null` (`.kind` throws): "voice error".
    for data in ["", "nope", "null"] {
        let mut v = started();
        v.stream_event(SID, msg("error", data));
        assert_eq!(
            v.error().map(|e| e.text.as_str()),
            Some("voice error"),
            "{data:?}"
        );
    }
}

#[test]
fn a_stream_without_a_session_lets_go_of_the_microphone() {
    for (data, error, notice) in [
        (r#"{"kind":"no-auth"}"#, None, NO_ACCOUNT),
        (
            r#"{"kind":"open-failed","message":"no route"}"#,
            Some("no route"),
            "Dictation couldn't start: no route.",
        ),
    ] {
        let mut v = started();
        v.audio(&[1; 1600]);
        assert_eq!(v.stream_event(SID, msg("error", data)), teardown());
        assert_eq!(v.error().map(|e| e.text.as_str()), error);
        assert_eq!(v.footer_notice(), Some(notice));
        assert_eq!(v.pending_chunks(), 0);
        assert!(!v.listening());
        // And the next click starts again.
        assert!(!v.start("second0000".into(), "en").is_empty());
    }
}

#[test]
fn a_close_that_is_not_taken_ends_dictation() {
    for status in [Some(410), Some(503), None] {
        let mut v = ready();
        v.stop(false);
        assert!(v.close_settled("someone-else", status).is_empty());
        assert!(v.listening());
        assert_eq!(v.close_settled(SID, status), teardown());
        assert!(!v.listening());
        assert_eq!(v.notice(), None);
    }
    // Taken: the last words are still to come.
    let mut v = ready();
    v.stop(false);
    assert!(v.close_settled(SID, Some(200)).is_empty());
    assert!(v.listening());
}

#[test]
fn audio_that_is_not_taken_ends_dictation() {
    let unsent = describe_self_stop(&SelfStop::Unsent);
    let mut v = ready();
    for _ in 0..2 {
        for _ in 1..MAX_FAILED_UPLOADS {
            assert!(v.chunk_settled(SID, None).is_empty());
        }
        // One that arrives starts the count again.
        assert!(v.chunk_settled(SID, Some(200)).is_empty());
    }
    for _ in 1..MAX_FAILED_UPLOADS {
        v.chunk_settled(SID, Some(500));
    }
    assert!(!v.chunk_settled(SID, None).is_empty());
    assert!(!v.listening());
    assert_eq!(v.notice(), Some(unsent.as_str()));

    // The service never gets ready.
    let mut v = started();
    for _ in 0..MAX_PENDING_CHUNKS {
        assert!(v.audio(&[1; 1600]).is_empty());
    }
    assert!(!v.audio(&[1; 1600]).is_empty());
    assert!(!v.listening());
    assert_eq!(v.pending_chunks(), 0);
    assert_eq!(v.notice(), Some(unsent.as_str()));
}

#[test]
fn a_native_error_before_ready_is_a_connection_failure() {
    // useVoice.ts:346: `setError(prev => prev ?? "voice connection
    // failed")` only while never ready; after ready it is ignored.
    let mut v = started();
    assert!(v.stream_event(SID, StreamEvent::Error).is_empty());
    assert_eq!(
        v.error().map(|e| e.text.as_str()),
        Some("voice connection failed")
    );
    // An earlier error wins.
    let mut v = started();
    v.stream_event(SID, msg("error", r#"{"kind":"busy"}"#));
    v.stream_event(SID, StreamEvent::Error);
    assert_eq!(v.error().map(|e| e.text.as_str()), Some("busy"));
    let mut v = ready();
    v.stream_event(SID, StreamEvent::Error);
    assert_eq!(v.error(), None);
    assert!(v.listening());
    // The native `open` has no listener.
    let mut v = started();
    let before = v.clone();
    assert!(v.stream_event(SID, StreamEvent::Open).is_empty());
    assert_eq!(v, before);
}

#[test]
fn a_close_the_user_didnt_ask_for_is_a_self_stop_with_the_notice() {
    // useVoice.ts:351 → `endOnItsOwn` (:200): CC 2.1.307's notice, then
    // the teardown.
    let mut v = ready();
    let out = v.stream_event(SID, msg("close", r#"{"code":1011,"reason":"overloaded"}"#));
    assert_eq!(out, teardown());
    assert!(!v.listening());
    assert_eq!(
        v.notice(),
        Some(
            "Dictation stopped \u{2014} connection to the transcription service closed (1011: overloaded). The text so far is kept."
        )
    );
    // The proxy's idle reaper (`{"code":null,"reason":"idle-timeout"}`).
    let mut v = ready();
    v.stream_event(
        SID,
        msg("close", r#"{"code":null,"reason":"idle-timeout"}"#),
    );
    assert_eq!(
        v.notice(),
        Some(
            "Dictation stopped \u{2014} no audio reached the transcription service for 30 seconds. The text so far is kept."
        )
    );
}

#[test]
fn a_close_after_stop_is_expected_and_has_no_notice() {
    // useVoice.ts:203: `!s.userStopped`.
    let mut v = ready();
    v.stop(false);
    let out = v.stream_event(SID, msg("close", r#"{"code":1000,"reason":""}"#));
    assert_eq!(out, teardown());
    assert_eq!(v.notice(), None);
    assert!(!v.listening());
}

#[test]
fn events_of_a_closed_stream_are_dropped() {
    // `eventSource.close()` dispatches nothing more: a late event of an
    // earlier session doesn't reach the next one.
    let mut v = ready();
    v.stream_event(SID, msg("close", "{}"));
    v.start("second0000".into(), "en");
    let before = v.clone();
    assert!(v.stream_event(SID, msg("ready", "{}")).is_empty());
    assert!(
        v.stream_event(
            SID,
            msg("message", r#"{"type":"TranscriptText","data":"x"}"#)
        )
        .is_empty()
    );
    assert!(v.stream_event(SID, msg("close", "{}")).is_empty());
    assert_eq!(v, before);
    // A frame type with no listener changes nothing.
    assert!(v.stream_event("second0000", msg("ping", "{}")).is_empty());
    assert_eq!(v, before);
}

#[test]
fn a_410_for_the_current_session_ends_it_on_its_own() {
    // useVoice.ts:223: `res.status === 410 && sessionId === current` →
    // `endOnItsOwn({ kind: "gone" })`.
    let mut v = ready();
    assert!(v.chunk_settled("someone-else", Some(410)).is_empty());
    assert!(v.chunk_settled(SID, Some(204)).is_empty());
    assert!(
        v.chunk_settled(SID, None).is_empty(),
        "a failed fetch is retried"
    );
    assert!(v.listening());
    let out = v.chunk_settled(SID, Some(410));
    assert_eq!(out, teardown());
    assert_eq!(
        v.notice(),
        Some(
            "Dictation stopped \u{2014} the transcription session ended. The text so far is kept."
        )
    );
    // A second 410 after the teardown is a no-op (no session).
    assert!(v.chunk_settled(SID, Some(410)).is_empty());
}

// ------------------------------------------------------------ capture

#[test]
fn a_denied_microphone_sets_the_error_releases_the_upstream_and_tears_down() {
    // useVoice.ts:437: `NotAllowedError` → the permission message; the
    // close POST, then `cleanup()`.
    let mut v = started();
    let out = v.capture_failed(SID, &CaptureError::Denied);
    assert_eq!(
        out,
        vec![
            VoiceOut::PostClose {
                session_id: SID.into(),
                url: format!("/api/voice/close?id={SID}"),
                drain: false,
            },
            VoiceOut::ReleaseCapture,
            VoiceOut::CloseStream,
        ]
    );
    assert_eq!(
        v.error().map(|e| e.text.as_str()),
        Some("Microphone permission denied \u{2014} enable it for Claudius in System Settings.")
    );
    assert_eq!(v.notice(), None);
    assert!(!v.listening());
    assert_eq!(
        CaptureError::NoDevice.message(),
        "Requested device not found"
    );
    assert_eq!(CaptureError::Failed("busy".into()).message(), "busy");
}

#[test]
fn a_capture_that_settles_after_its_session_ended_is_dropped() {
    // useVoice.ts:376 / :436: the session ended (or a new one started)
    // while the permission prompt was up.
    let mut v = started();
    assert!(v.capture_live(SID));
    v.stop(true);
    assert!(!v.capture_live(SID));
    assert!(v.capture_failed(SID, &CaptureError::Denied).is_empty());
    assert_eq!(v.error(), None);
}

// ------------------------------------------------------------ stop

#[test]
fn stop_flushes_the_tail_stops_the_mic_and_asks_the_upstream_to_finalize() {
    // useVoice.ts:470: the partial batch first, then the mic, then the
    // close POST; the stream stays open for the final transcript.
    let mut v = ready();
    v.audio(&[3; 1000]);
    let out = v.stop(false);
    assert_eq!(
        out,
        vec![
            VoiceOut::PostChunk {
                session_id: SID.into(),
                url: format!("/api/voice/chunk?id={SID}"),
                bytes: vec![3; 1000],
            },
            VoiceOut::StopCapture,
            VoiceOut::PostClose {
                session_id: SID.into(),
                url: format!("/api/voice/close?id={SID}"),
                drain: true,
            },
        ]
    );
    assert!(v.listening(), "until the upstream's close");
    assert_eq!(v.session_id(), Some(SID));
    // The final transcript still lands.
    assert_eq!(
        v.stream_event(
            SID,
            msg("message", r#"{"type":"TranscriptText","data":"done"}"#)
        ),
        vec![VoiceOut::Transcript {
            text: "done".into(),
            is_final: true
        }]
    );
    // No tail: no chunk POST.
    let mut v = ready();
    assert_eq!(
        v.stop(false),
        vec![
            VoiceOut::StopCapture,
            VoiceOut::PostClose {
                session_id: SID.into(),
                url: format!("/api/voice/close?id={SID}"),
                drain: true,
            },
        ]
    );
    // Without a session: nothing.
    assert!(Voice::default().stop(false).is_empty());
    assert!(Voice::default().stop(true).is_empty());
}

#[test]
fn stop_for_send_releases_now_and_drops_what_still_arrives() {
    // useVoice.ts:458 (CC 2.1.311): the close POST, the teardown at once
    // (the mic goes idle as the message leaves), and transcripts in flight
    // are discarded; the tail batch is dropped with it.
    let mut v = ready();
    v.audio(&[3; 1000]);
    let out = v.stop(true);
    assert_eq!(
        out,
        vec![
            VoiceOut::PostClose {
                session_id: SID.into(),
                url: format!("/api/voice/close?id={SID}"),
                drain: false,
            },
            VoiceOut::ReleaseCapture,
            VoiceOut::CloseStream,
        ]
    );
    assert!(!v.listening());
    assert_eq!(v.upload_fill(), 0);
    assert_eq!(v.notice(), None);
}

#[test]
fn nothing_arrives_after_stop_for_send_and_the_next_start_takes_transcripts() {
    // useVoice.ts:284: `discardTranscript` drops the session's transcripts;
    // the same `stop()` closes the stream (`cleanup()`), which dispatches
    // nothing more, so the flag is never reached in the TS either. `start()`
    // clears it (:239).
    let mut v = ready();
    v.stop(true);
    assert!(
        v.stream_event(
            SID,
            msg("message", r#"{"type":"TranscriptText","data":"late"}"#)
        )
        .is_empty()
    );
    v.start("second0000".into(), "en");
    v.stream_event("second0000", msg("ready", "{}"));
    assert_eq!(
        v.stream_event(
            "second0000",
            msg("message", r#"{"type":"TranscriptText","data":"new"}"#)
        ),
        vec![VoiceOut::Transcript {
            text: "new".into(),
            is_final: true
        }]
    );
}

#[test]
fn unmount_tears_down_without_a_close_post() {
    // useVoice.ts:497: `return () => cleanup()`.
    let mut v = ready();
    assert_eq!(v.unmount(), teardown());
    assert!(!v.listening());
}

// ------------------------------------------------------------ the mic

#[test]
fn the_mic_buttons_title_and_tone_follow_error_listening_and_notice() {
    // PromptInput.tsx:2258 (title) and :2273 (colour).
    let mut v = Voice::default();
    assert_eq!(v.mic_title(), "Voice dictation");
    assert_eq!(v.mic_tone(), MicTone::Idle);
    v.start(SID.into(), "en");
    // CC 2.1.347: starting until capture is granted and wired.
    assert_eq!(
        v.mic_title(),
        "Starting microphone\u{2026} Click to cancel."
    );
    assert_eq!(v.mic_tone(), MicTone::Starting);
    v.capture_started(SID);
    assert_eq!(v.mic_title(), "Stop dictation");
    assert_eq!(v.mic_tone(), MicTone::Listening);
    // An error wins the title, even while listening (the tone stays red).
    v.stream_event(SID, msg("error", r#"{"kind":"busy"}"#));
    assert_eq!(v.mic_title(), "Voice: busy");
    assert_eq!(v.mic_tone(), MicTone::Listening);
    // A self-stop: amber, the notice in the title.
    let mut v = ready();
    v.stream_event(SID, msg("close", r#"{"code":1000,"reason":"limit"}"#));
    let notice = "Dictation stopped by the transcription service: limit. The text so far is kept.";
    assert_eq!(v.notice(), Some(notice));
    assert_eq!(v.mic_title(), format!("{notice} Click to dictate again."));
    assert_eq!(v.mic_tone(), MicTone::Warn);
    assert_eq!(v.footer_notice(), Some(notice));
    v.dismiss_notice();
    assert_eq!(v.mic_tone(), MicTone::Idle);
    assert_eq!(v.footer_notice(), None);
    // An error alone is amber too.
    let mut v = started();
    v.capture_failed(SID, &CaptureError::Failed("busy".into()));
    assert_eq!(v.mic_tone(), MicTone::Warn);
    assert_eq!(v.mic_title(), "Voice: busy");
}

#[test]
fn the_footer_notice_hides_while_listening() {
    // PromptInput.tsx:2385: `voice.notice && !voice.listening`. A notice
    // can't outlive a start (`setNotice(null)`), so only a hint set
    // mid-session would show while listening; the footer waits.
    let mut v = ready();
    v.stream_event(SID, msg("close", "{}"));
    assert!(v.footer_notice().is_some());
    v.start("second0000".into(), "en");
    assert_eq!(v.footer_notice(), None);
}

// ------------------------------------------------------------ the notice

#[test]
fn describe_self_stop_names_why_and_keeps_the_text() {
    // voice-stop-notice.ts:47.
    let close = |code: Option<f64>, reason: Option<&str>| {
        describe_self_stop(&SelfStop::Close {
            code,
            reason: reason.map(str::to_owned),
        })
    };
    assert_eq!(
        describe_self_stop(&SelfStop::Gone),
        "Dictation stopped \u{2014} the transcription session ended. The text so far is kept."
    );
    assert_eq!(
        close(Some(1000.0), Some("idle-timeout")),
        "Dictation stopped \u{2014} no audio reached the transcription service for 30 seconds. The text so far is kept."
    );
    assert_eq!(
        close(Some(1000.0), Some("session limit")),
        "Dictation stopped by the transcription service: session limit. The text so far is kept."
    );
    assert_eq!(
        close(None, None),
        "Dictation stopped \u{2014} the transcription service ended the session. The text so far is kept."
    );
    assert_eq!(
        close(Some(1000.0), Some("   ")),
        "Dictation stopped \u{2014} the transcription service ended the session. The text so far is kept."
    );
    assert_eq!(
        close(Some(1006.0), None),
        "Dictation stopped \u{2014} connection to the transcription service closed (1006). The text so far is kept."
    );
    assert_eq!(
        close(Some(4001.5), Some("bye")),
        "Dictation stopped \u{2014} connection to the transcription service closed (4001.5: bye). The text so far is kept."
    );
}

#[test]
fn clean_reason_flattens_control_characters_and_whitespace_and_truncates() {
    // voice-stop-notice.ts:34.
    assert_eq!(clean_reason(None), None);
    assert_eq!(clean_reason(Some("")), None);
    assert_eq!(clean_reason(Some(" \t\n ")), None);
    assert_eq!(
        clean_reason(Some("  bad\u{0}\u{1}line\r\nbreak\u{7f}x  ")).as_deref(),
        Some("bad line break x")
    );
    // JS `\s` includes NBSP and BOM, not NEL.
    assert_eq!(
        clean_reason(Some("a\u{a0}\u{feff}b\u{85}c")).as_deref(),
        Some("a b\u{85}c")
    );
    // An idle-timeout spelled with noise still matches after cleaning.
    assert_eq!(
        clean_reason(Some("\nidle-timeout\t")).as_deref(),
        Some(VOICE_IDLE_TIMEOUT_REASON)
    );
    // 120 UTF-16 units stay; 121 become 119 and `…`.
    let exact = "x".repeat(120);
    assert_eq!(clean_reason(Some(&exact)).as_deref(), Some(exact.as_str()));
    let long = "y".repeat(121);
    assert_eq!(
        clean_reason(Some(&long)),
        Some(format!("{}\u{2026}", "y".repeat(119)))
    );
    // Units, not chars: an astral character counts two.
    let astral = "\u{1f600}".repeat(60);
    assert_eq!(
        clean_reason(Some(&astral)).as_deref(),
        Some(astral.as_str())
    );
    let over = format!("{astral}z");
    assert_eq!(
        clean_reason(Some(&over)),
        Some(format!("{}\u{fffd}\u{2026}", "\u{1f600}".repeat(59)))
    );
}

#[test]
fn parse_close_frame_tolerates_junk() {
    // voice-stop-notice.ts:68.
    assert_eq!(parse_close_frame(None), (None, None));
    assert_eq!(parse_close_frame(Some("")), (None, None));
    assert_eq!(parse_close_frame(Some("nope")), (None, None));
    assert_eq!(parse_close_frame(Some("null")), (None, None));
    assert_eq!(
        parse_close_frame(Some(r#"{"code":1000,"reason":"bye"}"#)),
        (Some(1000.0), Some("bye".into()))
    );
    assert_eq!(
        parse_close_frame(Some(r#"{"code":"1000","reason":5}"#)),
        (None, None)
    );
    // `Number.isFinite`: JSON's `1e400` is Infinity.
    assert_eq!(parse_close_frame(Some(r#"{"code":1e400}"#)), (None, None));
}

// ------------------------------------------------------------ the worklet

fn samples(chunk: &[u8]) -> Vec<i16> {
    chunk
        .chunks(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect()
}

#[test]
fn to_int16_scales_asymmetrically_and_truncates() {
    // voice-recorder-worklet.js:45: `s < 0 ? s * 32768 : s * 32767`, into
    // an Int16Array (truncation).
    assert_eq!(to_int16(0.0), 0);
    assert_eq!(to_int16(1.0), 32767);
    assert_eq!(to_int16(-1.0), -32768);
    assert_eq!(to_int16(1.5), 32767, "clamped");
    assert_eq!(to_int16(-7.0), -32768, "clamped");
    assert_eq!(to_int16(0.5), 16383);
    assert_eq!(to_int16(-0.5), -16384);
    assert_eq!(to_int16(-0.00001), 0, "toward zero");
    assert_eq!(to_int16(f64::NAN), 0);
}

#[test]
fn the_worklet_emits_800_sample_chunks_at_16_khz() {
    // voice-recorder-worklet.js:23 and :79: 48 kHz in, every third sample
    // out, a chunk each 800 output samples (2,400 input).
    let mut r = Resampler::new(48_000.0);
    let quantum: Vec<f32> = (0..128).map(|i| i as f32 / 1024.0).collect();
    let mut chunks = Vec::new();
    for _ in 0..18 {
        chunks.extend(r.process(&quantum));
    }
    // 18 x 128 = 2,304 input samples → 768 outputs: no chunk yet.
    assert!(chunks.is_empty());
    chunks.extend(r.process(&quantum));
    // 2,432 inputs → 811 outputs: one chunk of 1,600 bytes.
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].len(), 1600);
    let s = samples(&chunks[0]);
    // Output n reads input 3n (the cursor carries across quanta: 128 is
    // not a multiple of 3).
    for (n, got) in s.iter().enumerate().take(100) {
        let want = to_int16(f64::from(((3 * n) % 128) as f32 / 1024.0));
        assert_eq!(*got, want, "sample {n}");
    }
    // An empty quantum (no track): nothing, the cursor kept.
    let before = r.cursor;
    assert!(r.process(&[]).is_empty());
    assert_eq!(r.cursor, before);
}

#[test]
fn the_worklet_interpolates_and_holds_the_last_sample_at_a_quantum_end() {
    // voice-recorder-worklet.js:66: `s0 + (s1 - s0) * frac`, and `s1 =
    // channel[i0]` past the quantum (no lookahead).
    let mut r = Resampler::new(44_100.0);
    let step = 44_100.0 / 16_000.0;
    let quantum = [0.0f32, 0.25, 0.5, 0.75];
    let mut want = Vec::new();
    let mut cursor = 0.0f64;
    while cursor < 4.0 {
        let i0 = cursor.floor() as usize;
        let s0 = f64::from(quantum[i0]);
        let s1 = quantum.get(i0 + 1).map_or(s0, |v| f64::from(*v));
        want.push(to_int16(s0 + (s1 - s0) * (cursor - i0 as f64)));
        cursor += step;
    }
    // 4 / 2.75625 → outputs at 0 and 2.75625: the second interpolates
    // between 0.5 and 0.75 at .75625.
    assert_eq!(want.len(), 2);
    assert_eq!(want[1], to_int16(0.5 + 0.25 * 0.756_25));
    // Run 800 quanta' worth so a chunk comes out, and compare its head.
    let mut out = Vec::new();
    for _ in 0..1200 {
        out.extend(r.process(&quantum));
    }
    let s = samples(&out[0]);
    assert_eq!(&s[..2], &want[..]);
    // At the quantum's end the last sample is held: input 3 with
    // frac > 0 reads 0.75 flat.
    let mut r = Resampler::new(16_000.0 * 3.5);
    let mut held = Vec::new();
    for _ in 0..800 {
        held.extend(r.process(&[0.0, 0.0, 0.0, 1.0]));
    }
    let s = samples(&held[0]);
    // Outputs at 0 and 3.5: the second holds input 3 (1.0).
    assert_eq!(s[0], 0);
    assert_eq!(s[1], 32767);
}

// ------------------------------------------------------------ the join

#[test]
fn dictation_joins_onto_the_text_typed_before_it() {
    // PromptInput.tsx:799: final → `(base + " " + text).trimStart()`, the
    // new base; interim → `(base ? base + " " : "") + text`.
    let mut d = Dictation::default();
    d.seed("fix the");
    assert_eq!(d.transcript("bug in", false), "fix the bug in");
    assert_eq!(d.base(), "fix the", "an interim leaves the base");
    assert_eq!(d.transcript("bug in main", true), "fix the bug in main");
    assert_eq!(d.base(), "fix the bug in main");
    assert_eq!(d.transcript("please", false), "fix the bug in main please");
    // From an empty box: no leading space.
    let mut d = Dictation::default();
    assert_eq!(d.transcript("hello", false), "hello");
    assert_eq!(d.transcript("hello", true), "hello");
    assert_eq!(d.transcript("again", true), "hello again");
    // `trimStart` (JS whitespace) only at the start of a final.
    let mut d = Dictation::default();
    d.seed("\u{a0}\n");
    assert_eq!(d.transcript("x", false), "\u{a0}\n x", "interim keeps it");
    assert_eq!(d.transcript("x ", true), "x ");
    d.clear();
    assert_eq!(d.base(), "");
}

#[test]
fn the_language_comes_from_the_posix_locale_or_the_fallback() {
    assert_eq!(posix_language(Some("en_US.UTF-8"), "en-US"), "en-US");
    assert_eq!(posix_language(Some("pt_BR"), "en-US"), "pt-BR");
    assert_eq!(posix_language(Some("de_DE@euro"), "en-US"), "de-DE");
    assert_eq!(posix_language(Some("fr"), "en-US"), "fr");
    for none in [None, Some(""), Some("C"), Some("POSIX"), Some("C.UTF-8")] {
        assert_eq!(posix_language(none, "en-US"), "en-US", "{none:?}");
    }
    assert_eq!(
        language_of(&posix_language(Some("pt_BR.UTF-8"), "en-US")),
        "pt"
    );
}

// Recorded from the TS helpers and the real AudioWorklet processor by
// rust/scripts/voice-client-golden.mjs.
fn voice_golden() -> Value {
    serde_json::from_str(include_str!(
        "../../tests/fixtures/voice_client_golden.json"
    ))
    .unwrap()
}

#[test]
fn self_stop_matches_the_typescript_frames_and_notices() {
    let golden = voice_golden();
    assert_eq!(describe_self_stop(&SelfStop::Gone), golden["gone"]);
    for frame in golden["frames"].as_array().unwrap() {
        let data = frame["data"].as_str();
        let (code, reason) = parse_close_frame(data);
        assert_eq!(code, frame["code"].as_f64(), "{data:?}");
        assert_eq!(reason.as_deref(), frame["reason"].as_str(), "{data:?}");
        let notice = describe_self_stop(&SelfStop::Close { code, reason });
        assert_eq!(notice, frame["notice"], "{data:?}");
    }
}

#[test]
fn resampler_matches_every_worklet_message_at_each_quantum() {
    use std::fmt::Write;

    let golden = voice_golden();
    let waveform: Vec<f32> = serde_json::from_value(golden["waveform"].clone()).unwrap();
    for capture in golden["captures"].as_array().unwrap() {
        let rate = capture["rate"].as_f64().unwrap();
        let mut resampler = Resampler::new(rate);
        let mut samples = waveform.iter().copied().cycle();
        for (i, call) in capture["calls"].as_array().unwrap().iter().enumerate() {
            let len = call["length"].as_u64().unwrap() as usize;
            let input: Vec<_> = samples.by_ref().take(len).collect();
            let chunks = resampler.process(&input);
            let expected = call["chunks"].as_array().unwrap();
            assert_eq!(chunks.len(), expected.len(), "{rate} Hz, call {i}");
            for (chunk, want) in chunks.iter().zip(expected) {
                let mut hex = String::with_capacity(chunk.len() * 2);
                for byte in chunk {
                    write!(hex, "{byte:02x}").unwrap();
                }
                assert_eq!(hex, *want, "{rate} Hz, call {i}");
            }
        }
    }
}
