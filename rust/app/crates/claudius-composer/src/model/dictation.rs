//! Voice dictation in the composer (U07c3, U42): the mic button's toggle
//! (immediate cancel while starting, CC 2.1.347), the hook's events, the
//! transcript joined onto the typed text (PromptInput.tsx:794), self-stops on
//! edit / mic loss / hidden window (CC 2.1.332), and held Send while dictating
//! to keep trailing words (CC 2.1.335).

use super::{Composer, Out, SessionView, Timer};
use crate::voice::{
    self, CaptureError, HeldVoiceSendStep, MicToggleAction, PendingVoiceSend, SelfStop,
    StreamEvent, VOICE_HIDDEN_STOP_MS, VOICE_SEND_TAIL_TIMEOUT_MS, VoiceOut,
};

impl Composer {
    /// Whether a Send is currently held waiting for dictation's final words
    /// (CC 2.1.335).
    pub fn voice_send_held(&self) -> bool {
        self.pending_voice_send.is_some()
    }

    /// The mic button (`toggleVoice`, PromptInput.tsx:811, CC 2.1.347):
    /// - idle -> start dictation
    /// - starting (`listening && !recording`) -> cancel immediately (discard)
    /// - recording -> stop keeping tail (and if a Send was held, cancel it)
    pub fn toggle_voice(&mut self, session_id: String, lang: &str) -> Vec<Out> {
        let mut out = Vec::new();
        if self.pending_voice_send.is_some() {
            let mut cancelled = self.cancel_held_voice_send();
            out.append(&mut cancelled);
            return out;
        }
        let outs = match voice::mic_toggle_action(self.voice.listening(), self.voice.recording()) {
            MicToggleAction::Start => {
                self.dictation.seed(&self.value);
                self.voice.start(session_id, lang)
            }
            MicToggleAction::Stop => self.voice.stop(false),
            MicToggleAction::Cancel => {
                self.dictation.clear();
                self.voice.stop(true)
            }
        };
        let mut ran = self.run_voice(outs);
        out.append(&mut ran);
        self.time_hidden_dictation(&mut out);
        out
    }

    /// CC 2.1.347: the microphone capture is now live for `session_id`.
    pub fn voice_capture_started(&mut self, session_id: &str) {
        self.voice.capture_started(session_id);
    }

    /// An event of the stream opened for `session_id`.
    pub fn voice_stream(&mut self, session_id: &str, ev: StreamEvent) -> Vec<Out> {
        let outs = self.voice.stream_event(session_id, ev);
        let mut out = self.run_voice(outs);
        self.check_held_voice_send(&mut out);
        out
    }

    /// A chunk from the microphone.
    pub fn voice_audio(&mut self, chunk: &[u8]) -> Vec<Out> {
        let outs = self.voice.audio(chunk);
        self.run_voice(outs)
    }

    /// A chunk POST's status (`None`: the fetch rejected).
    pub fn voice_chunk_settled(&mut self, session_id: &str, status: Option<u16>) -> Vec<Out> {
        let outs = self.voice.chunk_settled(session_id, status);
        let mut out = self.run_voice(outs);
        self.check_held_voice_send(&mut out);
        out
    }

    /// The close POST's status.
    pub fn voice_close_settled(&mut self, session_id: &str, status: Option<u16>) -> Vec<Out> {
        let outs = self.voice.close_settled(session_id, status);
        let mut out = self.run_voice(outs);
        self.check_held_voice_send(&mut out);
        out
    }

    /// The microphone didn't start.
    pub fn voice_capture_failed(&mut self, session_id: &str, err: &CaptureError) -> Vec<Out> {
        let outs = self.voice.capture_failed(session_id, err);
        let mut out = self.run_voice(outs);
        self.check_held_voice_send(&mut out);
        out
    }

    /// CC 2.1.332: the microphone track ended unexpectedly while dictating.
    pub fn voice_mic_ended(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        if !self.voice.listening() {
            return out;
        }
        self.clear_voice_timers(&mut out);
        self.pending_voice_send = None;
        self.held_voice_view = None;
        self.dictation.clear();
        let outs = self.voice.stop_with_notice(&SelfStop::MicEnded);
        out.extend(self.run_voice(outs));
        out
    }

    /// CC 2.1.332: window/tab visibility changed. Staying hidden for
    /// [`VOICE_HIDDEN_STOP_MS`] while dictating stops dictation with a notice.
    pub fn voice_visibility_changed(&mut self, hidden: bool) -> Vec<Out> {
        let mut out = Vec::new();
        if self.window_hidden != hidden {
            self.window_hidden = hidden;
            self.time_hidden_dictation(&mut out);
        }
        out
    }

    /// `useVoice`'s effect on `listening`: dictation in a hidden window gets
    /// its [`VOICE_HIDDEN_STOP_MS`], from when it is hidden or from when it
    /// starts there.
    fn time_hidden_dictation(&mut self, out: &mut Vec<Out>) {
        let old = self.voice_hidden_timer.take();
        self.clear_timer(out, old);
        if self.window_hidden && self.voice.listening() {
            self.voice_hidden_timer =
                Some(self.set_timer(out, Timer::VoiceHidden, VOICE_HIDDEN_STOP_MS));
        }
    }

    /// CC 2.1.335: cancel a held Send (Escape, mic click, or editing).
    pub fn cancel_held_voice_send(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        if self.pending_voice_send.take().is_none() {
            return out;
        }
        self.held_voice_view = None;
        let old = self.voice_send_timer.take();
        self.clear_timer(&mut out, old);
        self.stop_dictation_for_send(&mut out);
        out
    }

    /// `clearInput`'s first lines (PromptInput.tsx:1258): the held Send and
    /// the dictation go, and what still arrives is dropped.
    pub(super) fn drop_dictation(&mut self, out: &mut Vec<Out>) {
        self.pending_voice_send = None;
        self.held_voice_view = None;
        let old = self.voice_send_timer.take();
        self.clear_timer(out, old);
        self.stop_dictation_for_send(out);
    }

    /// The footer notice's "· dismiss" (`voice.dismissNotice`).
    pub fn dismiss_voice_notice(&mut self) {
        self.voice.dismiss_notice();
    }

    /// Stop dictation because the user edited the box while dictating (CC 2.1.332).
    pub(super) fn stop_dictation_on_edit(&mut self, out: &mut Vec<Out>) {
        if !self.voice.listening() {
            return;
        }
        self.clear_voice_timers(out);
        self.pending_voice_send = None;
        self.held_voice_view = None;
        self.dictation.clear();
        let outs = self.voice.stop_with_notice(&SelfStop::Edited);
        out.extend(self.run_voice(outs));
    }

    /// Defer a Send while dictating so the last spoken words land first (CC 2.1.335).
    pub(super) fn hold_send_for_dictation(&mut self, view: &SessionView, out: &mut Vec<Out>) {
        self.pending_voice_send = Some(PendingVoiceSend {
            session_id: self.session_id.clone(),
        });
        self.held_voice_view = Some(view.clone());
        let old = self.voice_send_timer.take();
        self.clear_timer(out, old);
        self.voice_send_timer =
            Some(self.set_timer(out, Timer::VoiceSendTail, VOICE_SEND_TAIL_TIMEOUT_MS));
        let outs = self.voice.stop(false);
        let mut ran = self.run_voice(outs);
        out.append(&mut ran);
    }

    /// Check whether a held voice Send should now dispatch or drop.
    pub(super) fn check_held_voice_send(&mut self, out: &mut Vec<Out>) {
        match voice::held_voice_send_step(
            self.pending_voice_send.as_ref(),
            self.voice.listening(),
            self.session_id.as_deref(),
        ) {
            HeldVoiceSendStep::Wait => {}
            HeldVoiceSendStep::Drop => {
                self.pending_voice_send = None;
                self.held_voice_view = None;
                let old = self.voice_send_timer.take();
                self.clear_timer(out, old);
                self.stop_dictation_for_send(out);
            }
            HeldVoiceSendStep::Dispatch => {
                self.pending_voice_send = None;
                let old = self.voice_send_timer.take();
                self.clear_timer(out, old);
                let view = self
                    .held_voice_view
                    .take()
                    .or_else(|| self.last_view.clone())
                    .unwrap_or_default();
                let mut sent = self.submit_now(&view);
                out.append(&mut sent);
            }
        }
    }

    /// Fallback timeout for a held voice Send fired: dispatch what's in the box.
    pub(super) fn voice_send_tail_timeout(&mut self, out: &mut Vec<Out>) {
        if self.pending_voice_send.take().is_none() {
            return;
        }
        let view = self
            .held_voice_view
            .take()
            .or_else(|| self.last_view.clone())
            .unwrap_or_default();
        self.stop_dictation_for_send(out);
        let mut sent = self.submit_now(&view);
        out.append(&mut sent);
    }

    /// Hidden-window timeout fired while dictating (CC 2.1.332).
    pub(super) fn voice_hidden_timeout(&mut self, out: &mut Vec<Out>) {
        if !self.voice.listening() {
            return;
        }
        self.pending_voice_send = None;
        self.held_voice_view = None;
        let old = self.voice_send_timer.take();
        self.clear_timer(out, old);
        self.dictation.clear();
        let outs = self.voice.stop_with_notice(&SelfStop::Hidden);
        out.extend(self.run_voice(outs));
    }

    pub(super) fn clear_voice_timers(&mut self, out: &mut Vec<Out>) {
        let t1 = self.voice_send_timer.take();
        self.clear_timer(out, t1);
        let t2 = self.voice_hidden_timer.take();
        self.clear_timer(out, t2);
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
        let old = self.voice_hidden_timer.take();
        self.clear_timer(out, old);
        if self.voice.listening() {
            out.extend(self.voice.stop(true).into_iter().map(Out::Voice));
        }
    }

    /// The hook's unmount cleanup.
    pub(super) fn unmount_voice(&mut self, out: &mut Vec<Out>) {
        self.clear_voice_timers(out);
        self.pending_voice_send = None;
        self.held_voice_view = None;
        out.extend(self.voice.unmount().into_iter().map(Out::Voice));
    }
}
