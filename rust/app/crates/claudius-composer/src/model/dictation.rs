//! Voice dictation in the composer (U07c3): the mic button's toggle, the
//! hook's events, the transcript joined onto the typed text
//! (PromptInput.tsx:794; dictation counts as typing), and CC 2.1.311's
//! `stopDictationForSend` from the send paths.

use super::{Composer, Out};
use crate::voice::{CaptureError, StreamEvent, VoiceOut};

impl Composer {
    /// The mic button (`toggleVoice`, PromptInput.tsx:811): while listening
    /// it stops (the stream stays for the final transcript); else the box's
    /// text becomes the base and dictation starts, `session_id` being a
    /// fresh `crypto.randomUUID()` without its dashes
    /// ([`crate::voice::session_id_of`]) and `lang` the language
    /// ([`crate::voice::language_of`]).
    pub fn toggle_voice(&mut self, session_id: String, lang: &str) -> Vec<Out> {
        let outs = if self.voice.listening() {
            self.voice.stop(false)
        } else {
            self.dictation.seed(&self.value);
            self.voice.start(session_id, lang)
        };
        self.run_voice(outs)
    }

    /// An event of the stream opened for `session_id`.
    pub fn voice_stream(&mut self, session_id: &str, ev: StreamEvent) -> Vec<Out> {
        let outs = self.voice.stream_event(session_id, ev);
        self.run_voice(outs)
    }

    /// A chunk from the microphone.
    pub fn voice_audio(&mut self, chunk: &[u8]) -> Vec<Out> {
        let outs = self.voice.audio(chunk);
        self.run_voice(outs)
    }

    /// A chunk POST's status (`None`: the fetch rejected).
    pub fn voice_chunk_settled(&mut self, session_id: &str, status: Option<u16>) -> Vec<Out> {
        let outs = self.voice.chunk_settled(session_id, status);
        self.run_voice(outs)
    }

    /// The microphone didn't start.
    pub fn voice_capture_failed(&mut self, session_id: &str, err: &CaptureError) -> Vec<Out> {
        let outs = self.voice.capture_failed(session_id, err);
        self.run_voice(outs)
    }

    /// The footer notice's "· dismiss" (`voice.dismissNotice`).
    pub fn dismiss_voice_notice(&mut self) {
        self.voice.dismiss_notice();
    }

    /// The hook's outs: transcripts go into the box, the rest to the host.
    fn run_voice(&mut self, outs: Vec<VoiceOut>) -> Vec<Out> {
        let mut out = Vec::new();
        for o in outs {
            match o {
                VoiceOut::Transcript { text, is_final } => {
                    self.dictate(&mut out, &text, is_final);
                }
                o => out.push(Out::Voice(o)),
            }
        }
        out
    }

    /// `useVoice`'s callback (PromptInput.tsx:796): dictation bypasses the
    /// editor's `onChange`, so it flags typing itself (the debounced draft
    /// save follows); the text is set as a model write (the caret at the
    /// end, as setting a textarea's value leaves it) without the picker
    /// refresh `onChange` does.
    fn dictate(&mut self, out: &mut Vec<Out>, text: &str, is_final: bool) {
        self.user_typed = true;
        let next = self.dictation.transcript(text, is_final);
        let len = next.len();
        self.set_value(next, len);
        self.commit_into(out);
    }

    /// `stopDictationForSend` (PromptInput.tsx:830, CC 2.1.311): from the
    /// post-dispatch reset of every send path, so a send that bounces keeps
    /// dictating. The base empties, and a live session stops discarding
    /// what still arrives (it belongs to the message that left).
    pub(super) fn stop_dictation_for_send(&mut self, out: &mut Vec<Out>) {
        self.dictation.clear();
        if self.voice.listening() {
            out.extend(self.voice.stop(true).into_iter().map(Out::Voice));
        }
    }

    /// The hook's unmount cleanup.
    pub(super) fn unmount_voice(&mut self, out: &mut Vec<Out>) {
        out.extend(self.voice.unmount().into_iter().map(Out::Voice));
    }
}
