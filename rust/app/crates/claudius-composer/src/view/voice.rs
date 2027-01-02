//! Voice dictation on screen (U07c3): what the host gives the composer to
//! dictate with ([`VoiceLink`]: the voice routes; [`AudioSource`]: the
//! microphone), the view running the model's [`VoiceOut`]s over them, the
//! mic button (PromptInput.tsx:2249) and the footer's self-stop notice
//! (:2385).
//!
//! Browser → native: `new EventSource(url)` is [`VoiceLink::event_source`]
//! (its dispatched events, in order; dropping the [`VoiceStream`] is
//! `es.close()`); `fetch(url, { method: "POST" })` is [`VoiceLink::post`];
//! `getUserMedia` + the AudioWorklet is [`AudioSource::start`] (16 kHz
//! mono Int16 chunks of 800 samples, as the worklet posts them, with the
//! platform's echo cancellation, noise suppression and gain control where
//! it has them); `track.stop()` is [`Capture::stop`], and dropping the
//! [`Capture`] is `cleanup()`'s release.

use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, Live, Message, Messages as _, Pressable as _, Role};
use claudius_client::env::{ClientEnv as _, SystemEnv};
use claudius_gpui_theme::motion::spinning;
use claudius_theme::{Rgba, Theme as Tokens, color};
use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Task, Window, WindowVisibility, div, px,
};

use super::live::KeepsFocus as _;
use super::{ComposerView, a, h, icon, step, tip};
use crate::voice::{self, CaptureError, MicTone, StreamEvent, VoiceOut};

/// The voice routes, as the page's `fetch` and `EventSource` reach them.
pub trait VoiceLink: Send + Sync + 'static {
    /// `new EventSource(url)` (origin-relative): its events as the browser
    /// dispatches them, until the returned stream is dropped (`close()`).
    fn event_source(&self, url: &str) -> VoiceStream;

    /// `fetch(url, { method: "POST", body })`: the response's status, or
    /// `None` when the fetch rejects. A body goes as
    /// `application/octet-stream`. The request runs to its end even if the
    /// receiver is dropped (fire and forget).
    fn post(&self, url: &str, body: Option<Vec<u8>>) -> oneshot::Receiver<Option<u16>>;
}

/// An open event source: its events, and its `close()` (run on drop).
pub struct VoiceStream {
    pub events: mpsc::UnboundedReceiver<StreamEvent>,
    close: Option<Box<dyn FnOnce() + Send>>,
}

impl VoiceStream {
    /// `events`, closed by `close` when dropped.
    pub fn new(
        events: mpsc::UnboundedReceiver<StreamEvent>,
        close: impl FnOnce() + Send + 'static,
    ) -> Self {
        VoiceStream {
            events,
            close: Some(Box::new(close)),
        }
    }
}

impl Drop for VoiceStream {
    fn drop(&mut self) {
        if let Some(close) = self.close.take() {
            close();
        }
    }
}

/// The microphone, as `getUserMedia` and the worklet give it.
pub trait AudioSource: Send + Sync + 'static {
    /// Starts capturing (the OS may ask for the microphone first): the
    /// chunks go to `chunks` (16 kHz mono Int16, little-endian, 800
    /// samples each, as the worklet posts them) until the capture is
    /// stopped or dropped. The receiver gets the live capture or why it
    /// failed; a capture that can't be handed over (the receiver is gone)
    /// is dropped, which stops it.
    fn start(
        &self,
        chunks: mpsc::UnboundedSender<Vec<u8>>,
    ) -> oneshot::Receiver<Result<Box<dyn Capture>, CaptureError>>;
}

/// A live microphone. Dropping it releases the device.
pub trait Capture: Send {
    /// `track.stop()`: no more chunks are captured.
    fn stop(&mut self);
}

/// A dictation's chunks on their way up, one at a time: the service hears
/// them in the order they were captured.
pub(super) struct Uploads {
    session_id: String,
    queue: mpsc::UnboundedSender<(String, Vec<u8>)>,
    worker: Task<()>,
}

impl Uploads {
    fn start(
        link: Arc<dyn VoiceLink>,
        session_id: String,
        window: &mut Window,
        cx: &mut Context<ComposerView>,
    ) -> Uploads {
        let (queue, mut chunks) = mpsc::unbounded::<(String, Vec<u8>)>();
        let sid = session_id.clone();
        let worker = cx.spawn_in(window, async move |this, cx| {
            while let Some((url, bytes)) = chunks.next().await {
                let status = link.post(&url, Some(bytes)).await.ok().flatten();
                let ok = this.update_in(cx, |this, window, cx| {
                    let outs = this.model.voice_chunk_settled(&sid, status);
                    this.run(outs, window, cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        });
        Uploads {
            session_id,
            queue,
            worker,
        }
    }
}

/// `navigator.language` where the host doesn't say (the port's locale is
/// en-US elsewhere: dates, numbers).
pub const DEFAULT_LANGUAGE: &str = "en-US";

/// The mic button's look (PromptInput.tsx:2273): its background, its
/// icon's colour, the hover background, whether it pulses, its icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MicLook {
    pub background: Option<Rgba>,
    pub foreground: Rgba,
    pub hover: Option<Rgba>,
    pub pulse: bool,
    pub icon: &'static str,
}

/// [`MicLook`] for `tone` in `theme`: listening is `bg-red-500/90
/// text-white animate-pulse` with `MicOff`; an error or notice
/// `text-amber-500`, else `text-[var(--muted)]`, both with
/// `hover:bg-[var(--panel)]` and `Mic`.
pub fn mic_look(tone: MicTone, theme: &Tokens) -> MicLook {
    let p = theme.palette;
    match tone {
        MicTone::Listening => MicLook {
            background: Some(color::with_opacity(step("red-500"), 90.0)),
            foreground: Rgba::from_rgb8(255, 255, 255),
            hover: None,
            pulse: true,
            icon: "MicOff",
        },
        MicTone::Starting => MicLook {
            background: Some(p.panel),
            foreground: p.foreground,
            hover: None,
            pulse: false,
            icon: "Loader2",
        },
        MicTone::Warn => MicLook {
            background: None,
            foreground: step("amber-500"),
            hover: Some(p.panel),
            pulse: false,
            icon: "Mic",
        },
        MicTone::Idle => MicLook {
            background: None,
            foreground: p.muted,
            hover: Some(p.panel),
            pulse: false,
            icon: "Mic",
        },
    }
}

impl ComposerView {
    /// Dictation over `link` and `audio` (U07c3), in `language`
    /// (`navigator.language`, e.g. `en-US`): the mic button shows
    /// (`voice.supported`).
    pub fn set_voice(
        &mut self,
        link: Arc<dyn VoiceLink>,
        audio: Arc<dyn AudioSource>,
        language: &str,
        cx: &mut Context<Self>,
    ) {
        self.voice_link = Some(link);
        self.audio = Some(audio);
        self.voice_lang = voice::language_of(language);
        cx.notify();
    }

    /// This system has no dictation: where the mic button would be, a crossed
    /// out one says `why` (GF12).
    pub fn set_no_dictation(&mut self, why: Option<&'static str>, cx: &mut Context<Self>) {
        if self.no_dictation != why {
            self.no_dictation = why;
            cx.notify();
        }
    }

    /// `voice.supported`: the host gave the composer a microphone and the
    /// voice routes.
    pub fn voice_supported(&self) -> bool {
        self.voice_link.is_some() && self.audio.is_some()
    }

    /// The mic button's click (`toggleVoice`).
    pub fn toggle_voice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.voice_supported() {
            return;
        }
        let sid = voice::session_id_of(&SystemEnv.random_uuid());
        let lang = self.voice_lang.clone();
        let outs = self.model.toggle_voice(sid, &lang);
        self.run(outs, window, cx);
    }

    /// The window was hidden or shown (`visibilitychange`).
    pub(super) fn on_window_visibility(
        &mut self,
        visibility: WindowVisibility,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hidden = visibility == WindowVisibility::Hidden;
        let outs = self.model.voice_visibility_changed(hidden);
        if !outs.is_empty() {
            self.run(outs, window, cx);
        }
    }

    /// The footer notice's "· dismiss".
    pub fn dismiss_voice_notice(&mut self, cx: &mut Context<Self>) {
        self.model.dismiss_voice_notice();
        cx.notify();
    }

    /// Whether a microphone is live (for tests: the capture the source
    /// handed over and not yet released).
    pub fn capture_held(&self) -> bool {
        self.capture.is_some()
    }

    /// Whether an event source is open.
    pub fn voice_stream_open(&self) -> bool {
        self.voice_stream.is_some()
    }

    /// Runs one of the hook's outs.
    pub(super) fn run_voice(&mut self, out: VoiceOut, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(link), Some(audio)) = (self.voice_link.clone(), self.audio.clone()) else {
            return;
        };
        match out {
            VoiceOut::OpenStream { session_id, url } => {
                let mut stream = link.event_source(&url);
                self.voice_stream = Some(cx.spawn_in(window, async move |this, cx| {
                    while let Some(ev) = stream.events.next().await {
                        let sid = session_id.clone();
                        let ok = this.update_in(cx, |this, window, cx| {
                            let outs = this.model.voice_stream(&sid, ev);
                            this.run(outs, window, cx);
                        });
                        if ok.is_err() {
                            break;
                        }
                    }
                    drop(stream);
                }));
            }
            VoiceOut::CloseStream => self.voice_stream = None,
            VoiceOut::StartCapture { session_id } => {
                let (tx, mut chunks) = mpsc::unbounded();
                let started = audio.start(tx);
                self.capture_task = Some(cx.spawn_in(window, async move |this, cx| {
                    let result = started
                        .await
                        .unwrap_or_else(|_| Err(CaptureError::Failed("capture ended".into())));
                    let live = this
                        .update_in(cx, |this, window, cx| match result {
                            Ok(capture) => {
                                if this.model.voice().capture_live(&session_id) {
                                    this.capture = Some(capture);
                                    this.model.voice_capture_started(&session_id);
                                    cx.notify();
                                    true
                                } else {
                                    // The session ended while the OS asked:
                                    // no live mic for nothing.
                                    drop(capture);
                                    false
                                }
                            }
                            Err(e) => {
                                let outs = this.model.voice_capture_failed(&session_id, &e);
                                this.run(outs, window, cx);
                                false
                            }
                        })
                        .unwrap_or(false);
                    if !live {
                        return;
                    }
                    while let Some(chunk) = chunks.next().await {
                        let ok = this.update_in(cx, |this, window, cx| {
                            let outs = this.model.voice_audio(&chunk);
                            this.run(outs, window, cx);
                        });
                        if ok.is_err() {
                            break;
                        }
                    }
                    // CC 2.1.332: if the capture ended unexpectedly while still
                    // actively recording, stop dictation and explain why.
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.model.voice().recording() && !this.model.voice().user_stopped() {
                            let outs = this.model.voice_mic_ended();
                            this.run(outs, window, cx);
                        }
                    });
                }));
            }
            VoiceOut::StopCapture => match self.capture.as_mut() {
                Some(c) => c.stop(),
                // Still starting: the start is given up.
                None => self.capture_task = None,
            },
            VoiceOut::ReleaseCapture => {
                if let Some(mut c) = self.capture.take() {
                    c.stop();
                }
                self.capture_task = None;
            }
            VoiceOut::PostChunk {
                session_id,
                url,
                bytes,
            } => {
                if self
                    .uploads
                    .as_ref()
                    .is_none_or(|u| u.session_id != session_id)
                {
                    self.uploads = Some(Uploads::start(link, session_id, window, cx));
                }
                if let Some(u) = &self.uploads {
                    let _ = u.queue.unbounded_send((url, bytes));
                }
            }
            VoiceOut::PostClose {
                session_id,
                url,
                drain,
            } => {
                let uploads = self.uploads.take_if(|u| u.session_id == session_id);
                let sent = match uploads {
                    Some(uploads) if drain => {
                        let Uploads { queue, worker, .. } = uploads;
                        // No more chunks: the worker ends with the last one.
                        drop(queue);
                        let limit = cx.background_executor().timer(Duration::from_millis(
                            voice::VOICE_CLOSE_DRAIN_TIMEOUT_MS as u64,
                        ));
                        cx.spawn(async move |_, _| {
                            // Past the limit the chunks not sent yet go too.
                            futures::future::select(worker, limit).await;
                            link.post(&url, None).await.ok().flatten()
                        })
                    }
                    _ => {
                        let sent = link.post(&url, None);
                        cx.spawn(async move |_, _| sent.await.ok().flatten())
                    }
                };
                cx.spawn_in(window, async move |this, cx| {
                    let status = sent.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        let outs = this.model.voice_close_settled(&session_id, status);
                        this.run(outs, window, cx);
                    });
                })
                .detach();
            }
            // The model applies transcripts itself.
            VoiceOut::Transcript { .. } => {}
        }
    }

    /// The mic button (PromptInput.tsx:2249): a 28 px square after the
    /// editor, its title the error, "Stop dictation", the notice or "Voice
    /// dictation"; red and pulsing while listening, amber after an error or
    /// a self-stop.
    pub(super) fn mic_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.voice_supported() {
            let why = self.no_dictation?;
            let muted = h(self.colors().muted);
            return Some(
                div()
                    .id("composer-no-dictation")
                    .debug_selector(|| "composer-no-dictation".into())
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(0.5)
                    .children(icon("MicOff", 14., muted))
                    .tooltip(tip(why.into()))
                    .role(Role::Image)
                    .aria_label(why)
                    .a11y()
                    .into_any_element(),
            );
        }
        let v = self.model.voice();
        let tone = v.mic_tone();
        let look = mic_look(tone, &Tokens::of(self.theme));
        let tone_name = match tone {
            MicTone::Listening => "listening",
            MicTone::Starting => "starting",
            MicTone::Warn => "warn",
            MicTone::Idle => "idle",
        };
        let glyph = div()
            .debug_selector(move || format!("composer-mic-{tone_name}"))
            .flex()
            .items_center()
            .justify_center()
            .children(icon(look.icon, 14., h(look.foreground)).map(|i| {
                // PromptInput.tsx:2756: the loader turns.
                if tone == MicTone::Starting {
                    spinning(i, "composer-mic-spin").into_any_element()
                } else {
                    i.into_any_element()
                }
            }));
        // A test finds the pulse by its box.
        let glyph = if look.pulse {
            div()
                .debug_selector(|| "composer-mic-pulse".into())
                .child(glyph)
        } else {
            glyph
        };
        let hover = look.hover;
        let c = self.colors();
        // `aria-describedby` (PromptInput.tsx:2267-2271): the footer's
        // self-stop notice, while the footer shows it.
        let described = v
            .footer_notice()
            .filter(|_| {
                self.model.send_failed_notice().is_none() && self.model.invisible_notice().is_none()
            })
            .map(str::to_owned);
        let button = div()
            .id("composer-mic")
            .debug_selector(|| "composer-mic".into())
            .size(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .when_some(look.background, |d, bg| d.bg(h(bg)))
            .when_some(hover, |d, bg| d.hover(move |s| s.bg(h(bg))))
            .tooltip(tip(v.mic_title()))
            .child(glyph)
            // An icon button, named by its `title` (PromptInput.tsx:2258).
            .pressable(Role::Button, v.mic_title(), c.accent)
            .keeps_focus()
            .when_some(described, |d, notice| d.aria_description(notice))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_voice(window, cx)))
            // CC 2.1.347: while the microphone is being acquired.
            .a11y_busy(tone == MicTone::Starting);
        Some(if look.pulse {
            // `animate-pulse` on the whole button, background and glyph.
            claudius_gpui_theme::motion::pulse(button, "composer-mic-pulse").into_any_element()
        } else {
            button.into_any_element()
        })
    }

    /// The footer's self-stop notice (PromptInput.tsx:2397): `MicOff` at
    /// 1.1 em of the footer's `text` × 0.79, the notice (truncated, its
    /// title the whole), "· dismiss".
    pub(super) fn voice_notice(
        &self,
        notice: &str,
        text: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = self.colors();
        let amber = h(step("amber-400"));
        let muted70 = a(c.muted, 70.);
        let fg = h(c.foreground);
        let label = notice.to_owned();
        // `role="status"` (PromptInput.tsx:2396).
        div()
            .id("composer-voice-stop-notice")
            .a11y_message(Message::Status, Live::Polite, label.clone())
            .debug_selector(|| "composer-voice-stop-notice".into())
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .text_color(amber)
            .children(icon("MicOff", text * 0.79 * 1.1, amber))
            .child(
                div()
                    .id("composer-voice-stop-notice-text")
                    .min_w_0()
                    .truncate()
                    .tooltip(tip(label.clone()))
                    .child(label),
            )
            .child(
                div()
                    .id("composer-voice-stop-notice-dismiss")
                    .debug_selector(|| "composer-voice-stop-notice-dismiss".into())
                    .flex_none()
                    .text_color(muted70)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(fg))
                    .tooltip(tip("Dismiss".into()))
                    .child("\u{b7} dismiss")
                    // PromptInput.tsx:2403-2411.
                    .pressable(Role::Button, "\u{b7} dismiss", c.accent)
                    .keeps_focus()
                    .aria_description("Dismiss")
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_voice_notice(cx)))
                    .a11y(),
            )
            .into_any_element()
    }

    /// CC 2.1.335: the footer row shown while a Send is held waiting for
    /// dictation's final words ("Finishing dictation…").
    pub(super) fn voice_send_held_notice(&self, text: f32) -> AnyElement {
        let c = self.colors();
        let accent = h(c.accent);
        div()
            .id("composer-voice-send-held")
            .a11y_message(
                Message::Status,
                Live::Polite,
                "Finishing dictation\u{2026}".to_owned(),
            )
            .debug_selector(|| "composer-voice-send-held".into())
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .text_color(accent)
            .children(icon("Mic", text * 0.79 * 1.1, accent))
            .child("Finishing dictation\u{2026}")
            .into_any_element()
    }
}
