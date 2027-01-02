//! What a slash command typed in the composer asks of the shell (U07d,
//! U10c): the composer's [`ComposerEvent::Host`]s, run as ChatSurface runs
//! them. The help overlay opens on the command's usage
//! ([`Shell::open_help`]); a page is the shell's router ([`Shell::open_url`]);
//! a link opens in the platform's browser; a bare `/model` / `/effort` /
//! `/fast` opens the model picker when the rail's SessionCard claims it
//! (U09b: the card's picker is the status line's popover), and so does a
//! bare `/advisor` while the card is mounted (U09d: the picker holds the
//! advisor section); a bare `/goal`
//! opens the goal banner's editor; `/focus` and `/zen` set focus mode;
//! `/theme` fixes the appearance; `/copy` writes the clipboard.
//!
//! `/export`'s page is a download, saved natively (U07i, `download.rs`).
//!
//! The composer's focus (U07f) asks the shell whether the shown chat has a
//! permission card up and whether a window overlay holds the keys
//! ([`focus_probe`]). When the last prompt card in front of a pane's
//! composer closes and leaves the focus nowhere, the composer takes it
//! (U22l3, [`land_after_cards`]), as PromptInput's
//! `useRefocusAfterPromptCards` does in both stacks. The prompt cards ask it what the focused text field
//! holds (U08e, [`field_probe`]): the mid-draft guard on their own focus
//! and the resurrected ask's in-field check.
//!
//! The composer is PromptInput on ChatSurface's page: the shell tells it
//! which chat page it is on ([`Shell::chat_page`]), and leaving that page
//! (another route, another workspace) remounts it (U07n). So does the page
//! itself going away under the same route (U07o, [`Shell::page_gone`]): a
//! page load (the chat's `location.assign`) or a push through `RootPage`
//! (`/rewind`, `/resume <id>`, the cleared-from banner's Rewind), which
//! the TS unmounts while `/` renders and mounts again from
//! `RootRedirect`; ChatSurface's "Resuming previous session…" toast goes
//! with it.
//!
//! The chat container is PromptInput's whole-chat drop zone (U07c4,
//! `wideDropTarget`, [`drop_zone`]): a file drag over it shows the
//! composer's "Drop files to attach" overlay, and a drop attaches the
//! files as a drop on the composer does. The prompt cards sit over it: the
//! resurrected ask's backdrop takes its drops first, the permission / plan
//! / elicitation backdrops occlude it (no overlay, no drop), the inline ask
//! takes none, so files dropped on it reach the composer.
//!
//! Dictation (U07c3) runs over the mounted chat's voice routes
//! ([`LiveVoice`]: `/api/voice/stream`'s event source and the chunk /
//! close POSTs over the chat's transport) with the host's microphone
//! ([`Shell::set_audio_source`]; the platform's capture where there is
//! one, [`platform_audio`]). Without a microphone the mic button doesn't
//! show (`voice.supported`). [`sync_composer_host`] wires both each render.
//!
//! Named seams (nothing visible yet, the request is kept for tests):
//! any unknown overlay name (all ChatSurface overlays are now built:
//! `context`, `skills`, `diff`, `transcript`, `status`, `rename`,
//! `worktrees`, `output-style`, `mobile`, `cost`) and a page
//! that isn't a download (none today; `/export` with nothing to fetch it
//! over).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use claudius_chat::TranscriptView;
use claudius_composer::dispatch::{Host, PickerClaim};
use claudius_composer::focus::{FocusAt, HostFocus};
use claudius_composer::view::{
    AudioSource, DEFAULT_LANGUAGE, MoveFocus, NextStop, VoiceLink, VoiceStream, focus_where,
};
use claudius_composer::voice::{StreamEvent, posix_language};
use claudius_composer::{ComposerEvent, ComposerView, FocusProbe, HostFacts};
use claudius_gpui_theme::ThemeName;
use claudius_prompts::ChatPrompts;
use claudius_prompts::arm::UNREAD_FIELD;
use claudius_prompts::view::{CardStop, FieldProbe, PromptOverlays};
use claudius_status::view::Popup;
use claudius_transport::Request;
use claudius_transport::event_source::{EventSource, EventSourceEvent, EventSourceOptions};
use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui_kit::{
    App, ClipboardItem, Context, Div, Entity, ExternalPaths, FileDropEvent, Focusable as _,
    InteractiveElement as _, MouseMoveEvent, ParentElement as _, Subscription, WeakEntity, Window,
};

use crate::chat::LiveChat;
use crate::nav::FocusLevel;
use crate::pane::{PaneId, session_of};
use crate::route::{Route, WorkspacePage};
use crate::shell::{Appearance, Shell};
use crate::split_view::SplitPaneId;
use crate::targets::LiveComposer;

/// A bare `/advisor` where the rail's picker isn't this chat's
/// (ChatSurface.tsx:1913).
pub const SPLIT_ADVISOR: &str = "In the split pane, use /advisor <model> or /advisor off";
pub const WINDOW_ADVISOR: &str = "In this window, use /advisor <model> or /advisor off";
/// A bare `/goal` where no goal banner is mounted.
pub const PANE_GOAL: &str = "Here, use /goal <text> or /goal clear";

/// A host request a seam took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seam {
    /// `setOverlay(name)` for an overlay not built yet (U10b).
    Overlay(&'static str),
    /// `window.open(url)` on a page that isn't a download, or with no
    /// live chat or page fetch to download it over.
    Page(String),
}

/// A pane's reopened questions are answered from its own box, as the main
/// pane's are ([`Shell::send_prompts_from_the_box`]): sent mid-turn they say
/// "Message queued." (GF135).
pub(crate) fn answers_from_the_box(
    live: &Arc<LiveComposer>,
    view: &Entity<ComposerView>,
    window: &mut Window,
    cx: &mut App,
) {
    let mut sends = live.page_sends();
    let (live, view) = (Arc::downgrade(live), view.downgrade());
    window
        .spawn(cx, async move |cx| {
            while let Some((session, text)) = sends.next().await {
                let taken = view
                    .update_in(cx, |v, window, cx| {
                        v.send_prompt(&session, &text, window, cx)
                    })
                    .unwrap_or(false);
                if !taken && let Some(live) = live.upgrade() {
                    live.send_without_box(&session, text);
                }
            }
        })
        .detach();
}

/// The shell's half of the composer's slash commands.
#[derive(Default)]
pub(crate) struct SlashHost {
    pub(crate) sub: Option<Subscription>,
    seams: Vec<Seam>,
    /// The composer, for the cards' [`field_probe`].
    composer: Rc<RefCell<Option<WeakEntity<ComposerView>>>>,
    /// The main pane's dictation (U07c3).
    voice: PaneVoice,
    /// The microphone, once looked up.
    audio: Option<Microphone>,
    /// The page went away since the composer's last sync (U07o,
    /// [`Shell::page_gone`]).
    page_gone: bool,
    /// A pane's last prompt card closed (U22l3): its composer takes the
    /// focus if the card left it nowhere ([`land_after_cards`]).
    cards_closed: Option<CardsClosed>,
}

/// A pane whose last prompt card just closed (U22l3), and whether the
/// shell has drawn a frame since.
#[derive(Clone, Copy)]
struct CardsClosed {
    pane: SplitPaneId,
    drawn: bool,
}

/// The microphone every pane's dictation uses ([`Shell::set_audio_source`],
/// else the platform's), and its revision.
#[derive(Clone, Default)]
pub(crate) struct Microphone {
    source: Option<Arc<dyn AudioSource>>,
    rev: u64,
    /// Why there is none ([`no_dictation`]).
    missing: Option<&'static str>,
}

/// One pane's dictation (GF49): the voice routes over its own chat, and the
/// revision of the microphone its composer was given (`None`: not yet).
#[derive(Default)]
pub(crate) struct PaneVoice {
    link: LiveVoice,
    wired: Option<u64>,
}

/// The voice routes over the mounted chat's transport, on its runtime, as
/// the page's `fetch` and `EventSource` reach them (U07c3). Without a chat
/// an event source fails at once and a POST rejects.
#[derive(Clone, Default)]
pub(crate) struct LiveVoice {
    chat: Arc<Mutex<Option<LiveChat>>>,
}

impl LiveVoice {
    fn set_chat(&self, chat: Option<LiveChat>) {
        *self.chat.lock().unwrap_or_else(|e| e.into_inner()) = chat;
    }

    fn chat(&self) -> Option<LiveChat> {
        self.chat.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl VoiceLink for LiveVoice {
    fn event_source(&self, url: &str) -> VoiceStream {
        let (tx, rx) = mpsc::unbounded();
        let Some((transport, rt)) = self.chat().map(|c| c.transport()) else {
            let _ = tx.unbounded_send(StreamEvent::Error);
            return VoiceStream::new(rx, || {});
        };
        let url = url.to_owned();
        let task = rt.spawn(async move {
            let mut es = EventSource::open(transport, url, EventSourceOptions::default());
            while let Some(ev) = es.recv().await {
                let ev = match ev {
                    EventSourceEvent::Open => StreamEvent::Open,
                    EventSourceEvent::Message {
                        data, event_type, ..
                    } => StreamEvent::Message { event_type, data },
                    EventSourceEvent::Error { .. } => StreamEvent::Error,
                };
                if tx.unbounded_send(ev).is_err() {
                    break;
                }
            }
        });
        // `es.close()`: the task (and the source it owns) is aborted.
        VoiceStream::new(rx, move || task.abort())
    }

    fn post(&self, url: &str, body: Option<Vec<u8>>) -> oneshot::Receiver<Option<u16>> {
        let (tx, rx) = oneshot::channel();
        let Some((transport, rt)) = self.chat().map(|c| c.transport()) else {
            let _ = tx.send(None);
            return rx;
        };
        let mut req = Request::post(url);
        if let Some(bytes) = body {
            req = req
                .header("content-type", "application/octet-stream")
                .body(bytes);
        }
        rt.spawn(async move {
            let status = transport.fetch(req).await.ok().map(|r| r.status);
            let _ = tx.send(status);
        });
        rx
    }
}

/// The platform's microphone (16 kHz mono with echo cancellation, noise
/// suppression and gain control, U07c3a): on macOS `claudius-audio-mac`'s
/// AVAudioEngine input with voice processing, through the worklet's
/// resampler. Only from a bundle whose `Contents/Info.plist` declares
/// `NSMicrophoneUsageDescription` (claudius-bundle writes
/// electron-builder.yml's `mac.extendInfo` text, and signs with the
/// `com.apple.security.device.audio-input` entitlement): macOS kills a
/// process that touches the microphone without one. Elsewhere (`cargo
/// run`, the tests) there is none, so the mic button shows only when a
/// host gives a source ([`Shell::set_audio_source`]).
pub(crate) fn platform_audio() -> Option<Arc<dyn AudioSource>> {
    claudius_audio_mac::platform_audio()
}

/// What the message box says where the microphone button would be on a system
/// the app can't record on (GF12).
pub const NO_DICTATION: &str = "Dictation isn't available in the app on this system yet";

/// Why there is no dictation on `os` ([`std::env::consts::OS`]): only macOS
/// has a microphone backend. A Mac build that may not use the microphone has
/// nothing to say.
fn no_dictation(os: &str) -> Option<&'static str> {
    (os != "macos").then_some(NO_DICTATION)
}

/// `navigator.language`: on macOS the first of the system's preferred
/// languages, as Chromium takes it (U07c3a); elsewhere `$LANG`, else
/// en-US.
fn language() -> String {
    claudius_audio_mac::preferred_language()
        .unwrap_or_else(|| posix_language(std::env::var("LANG").ok().as_deref(), DEFAULT_LANGUAGE))
}

/// The main composer's host wiring, each render (shell.rs `sync_composer`).
pub(crate) fn sync_composer_host(
    this: &mut Shell,
    composer: &Entity<ComposerView>,
    cx: &mut Context<Shell>,
) {
    let mic = this.microphone();
    let chat = this.chat.as_ref().map(|c| c.chat.clone());
    this.slash.voice.sync(composer, chat, &mic, cx);
}

impl PaneVoice {
    /// A pane's composer's host wiring, each render: the pane takes the file
    /// drops (U07c4, `wideDropTarget`; [`drop_zone`]), and dictation follows
    /// the pane's own chat (U07c3).
    pub(crate) fn sync(
        &mut self,
        composer: &Entity<ComposerView>,
        chat: Option<LiveChat>,
        mic: &Microphone,
        cx: &mut App,
    ) {
        self.link.set_chat(chat);
        let wire = match &mic.source {
            Some(a) if self.wired != Some(mic.rev) => {
                self.wired = Some(mic.rev);
                let link: Arc<dyn VoiceLink> = Arc::new(self.link.clone());
                Some((link, a.clone()))
            }
            _ => None,
        };
        composer.update(cx, |v, cx| {
            v.set_wide_drop_target(true);
            v.set_no_dictation(mic.missing, cx);
            if let Some((link, audio)) = wire {
                v.set_voice(link, audio, &language(), cx);
            }
        });
    }
}

/// The composer's focus frame asks the page (U07f): is a permission card
/// up (PromptInput's become-ready focus looks for `[data-permission-modal]`
/// in the document, PromptInput.tsx:504; ChatSurface mounts the bound
/// session's card, ChatSurface.tsx:3091: here the shown tab's prompt
/// overlays), and does a window overlay (U10a) hold the keys.
pub(crate) fn focus_probe(cx: &mut Context<Shell>) -> FocusProbe {
    focus_probe_for_pane(crate::split_view::SplitPaneId::Primary, cx)
}

/// Active-pane-gated focus probe (U40): suppresses composer auto-focus when
/// another pane holds focus or an overlay/permission card is up in this pane.
pub(crate) fn focus_probe_for_pane(
    pane: crate::split_view::SplitPaneId,
    cx: &mut Context<Shell>,
) -> FocusProbe {
    let shell = cx.entity().downgrade();
    Rc::new(move |_, cx| {
        shell.upgrade().map_or_else(HostFocus::default, |s| {
            let s = s.read(cx);
            HostFocus {
                permission_up: s.permission_up_for_pane(pane, cx),
                overlay_open: s.modal_open(cx) || !s.is_pane_active(pane),
            }
        })
    })
}

/// Where Tab goes from a pane's box while one of its cards waits (GF1127): to
/// the card, which the transcript shows if the question is in it.
pub(crate) fn next_stop_for_pane(pane: PaneId, cx: &mut Context<Shell>) -> NextStop {
    let shell = cx.entity().downgrade();
    Rc::new(move |cx| {
        let pane = shell.upgrade()?.read(cx).pane(pane, cx)?;
        move_to_card(pane.prompts.as_ref()?, pane.view, cx)
    })
}

/// The move of a [`NextStop`] to the card of `prompts` that waits.
pub(crate) fn move_to_card(
    prompts: &ChatPrompts,
    transcript: Option<Entity<TranscriptView>>,
    cx: &App,
) -> Option<MoveFocus> {
    let stop = prompts.next_stop(cx)?;
    Some(Box::new(move |window, cx| {
        if let (CardStop::InTranscript(_), Some(view)) = (&stop, transcript) {
            view.update(cx, |v, cx| v.jump_to_latest(cx));
        }
        stop.focus(window, cx);
    }))
}

/// Whether a prompt card that gates the chat is up: a permission (blocking
/// or the docked auto-mode one), an ask (inline or resurrected), a plan or
/// an elicitation (ChatSurface's `promptCardOpen`, U22l3).
fn cards_up(o: &PromptOverlays) -> bool {
    let s = o.state();
    s.permission.is_some()
        || s.non_blocking_permission.is_some()
        || s.elicitation.is_some()
        || s.ask.is_some()
        || !s.plan.is_null()
        || o.resurrected().is_some()
}

/// Watches `tab`'s prompt cards (U22l3): when the last one closes while
/// the tab is shown in a pane, that pane's composer may take the focus
/// ([`land_after_cards`]).
pub(crate) fn watch_cards(prompts: &ChatPrompts, tab: String, cx: &mut Context<Shell>) {
    let was = std::cell::Cell::new(cards_up(prompts.overlays.read(cx)));
    cx.observe(&prompts.overlays, move |this: &mut Shell, overlays, cx| {
        let up = cards_up(overlays.read(cx));
        if !was.replace(up) || up {
            return;
        }
        let pane = if this.chat_tab().as_deref() == Some(tab.as_str()) {
            SplitPaneId::Primary
        } else if this.split_chat_tab().as_deref() == Some(tab.as_str()) {
            SplitPaneId::Split
        } else {
            return;
        };
        this.slash.cards_closed = Some(CardsClosed { pane, drawn: false });
        cx.notify();
    })
    .detach();
}

/// U22l3: after a pane's last prompt card closed, its composer takes the
/// focus if the card left it nowhere (on no element, or on the shell's
/// root, the page's `body`), as PromptInput's `useRefocusAfterPromptCards`
/// does one animation frame after the card unmounts: the pane active, no
/// window overlay up, the box enabled. Never from another control.
///
/// Called by the shell's render (`at_render`) and by its focus-lost
/// listener. The first render after the card closed lands it if the focus
/// is already nowhere; if the card's own control still holds it, that
/// control goes at the end of this frame and the focus-lost listener
/// lands it then. The next render forgets it.
pub(crate) fn land_after_cards(
    shell: &mut Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
    at_render: bool,
) {
    let Some(closed) = shell.slash.cards_closed else {
        return;
    };
    let nowhere = window.focused(cx).is_none_or(|f| f == shell.focus);
    if at_render && closed.drawn {
        shell.slash.cards_closed = None;
        return;
    }
    if !nowhere {
        if at_render {
            shell.slash.cards_closed = Some(CardsClosed {
                drawn: true,
                ..closed
            });
        }
        return;
    }
    shell.slash.cards_closed = None;
    if shell.modal_open(cx) || !shell.is_pane_active(closed.pane) {
        return;
    }
    let composer = match closed.pane {
        SplitPaneId::Primary => shell.composer(),
        SplitPaneId::Split => shell.split_composer(),
    };
    let Some(composer) = composer else {
        return;
    };
    let (editor, disabled) = {
        let v = composer.read(cx);
        (v.focus_handle(cx), v.model().input_disabled(v.session()))
    };
    if !disabled {
        window.focus(&editor, cx);
    }
}

/// What the prompt cards ask the page (U08e) about a field that isn't
/// theirs: the focused text field's text, as `document.activeElement.value`
/// (typing-focus.ts:30; the ask modal's `inField`,
/// AskUserQuestionPrompt.tsx:268), `None` when the focus isn't in a field
/// ([`focus_where`]). The composer's box answers its text; its sudo field
/// the password masked, so only its blankness shows; any other field (the
/// goal editor, the find bar, a rename, ...) [`UNREAD_FIELD`]: a focus
/// handle can't read another view's text, and counting it as typed in
/// keeps a card from taking the focus an Enter meant for that field would
/// then answer (CC 2.1.299). The cards' own fields are theirs to read
/// ([`claudius_prompts::view::PromptOverlays::focused_field`]).
///
/// It reads the composer through the host's slot ([`SlashHost::track`]),
/// never the shell: the cards ask while the shell is leased (its key
/// listener runs the cards' keys).
pub(crate) fn field_probe(host: &SlashHost) -> FieldProbe {
    probe_of(host.composer.clone())
}

/// [`field_probe`] over a window's one composer (a pop-out's).
pub(crate) fn composer_probe(composer: &Entity<ComposerView>) -> FieldProbe {
    probe_of(Rc::new(RefCell::new(Some(composer.downgrade()))))
}

fn probe_of(slot: Rc<RefCell<Option<WeakEntity<ComposerView>>>>) -> FieldProbe {
    Rc::new(move |window, cx| {
        let composer = slot.borrow().as_ref().and_then(|w| w.upgrade());
        let editor = composer.as_ref().map(|c| c.focus_handle(cx));
        match focus_where(window, cx, editor.as_ref()) {
            FocusAt::Elsewhere => None,
            FocusAt::Box => composer.map(|c| c.read(cx).model().value().to_owned()),
            // A page's own field can't be read.
            FocusAt::Page => Some(UNREAD_FIELD.to_owned()),
            FocusAt::Field => Some(
                composer
                    .and_then(|c| sudo_text(&c, window, cx))
                    .unwrap_or_else(|| UNREAD_FIELD.to_owned()),
            ),
        }
    })
}

/// The composer's sudo field's text when it has the focus, every
/// character but whitespace masked.
fn sudo_text(composer: &Entity<ComposerView>, window: &Window, cx: &App) -> Option<String> {
    let sudo = composer.read(cx).sudo_input();
    sudo.focus_handle(cx).is_focused(window).then(|| {
        sudo.read(cx)
            .value()
            .chars()
            .map(|ch| {
                if claudius_agent::js::is_whitespace(ch) {
                    ch
                } else {
                    '\u{2022}'
                }
            })
            .collect()
    })
}

/// ChatSurface's `<main data-pane-name="chat-area">` as PromptInput's
/// whole-chat drop zone (U07c4, PromptInput.tsx:1759), in each pane (GF49):
/// `el` (the chat container, `relative`) hands the pane's `composer` its file drags and drops and
/// carries the composer's overlay on top ([`ComposerView::drop_overlay`]).
/// A drag's move asks the container's hit test whether the pointer is over
/// it (see `claudius_composer::wide_drop`): the capture listener starts
/// the move at "not over", the container's own move listener (it runs
/// only while the container is hovered, so not under a modal card's
/// backdrop) says "over", and the move's end settles the overlay. GPUI's
/// drop listeners run innermost first and the first one takes the drop:
/// the resurrected ask's backdrop gets its own.
pub(crate) fn drop_zone(composer: Option<Entity<ComposerView>>, el: Div, cx: &mut App) -> Div {
    let Some(composer) = composer else {
        return el;
    };
    let overlay = composer.read(cx).drop_overlay(cx.has_active_drag());
    let (moved, over, dropped, exited) = (
        composer.clone(),
        composer.clone(),
        composer.clone(),
        composer,
    );
    el.on_drag_move::<ExternalPaths>(move |_, window, cx| {
        moved.update(cx, |v, _| v.wide_drag_moved());
        let c = moved.clone();
        window.defer(cx, move |window, cx| {
            if c.update(cx, |v, _| v.wide_drag_settle()) {
                window.refresh();
            }
        });
    })
    .on_mouse_move(move |_: &MouseMoveEvent, _, cx| {
        over.update(cx, |v, _| v.wide_drag_over_container());
    })
    .on_drop(move |paths: &ExternalPaths, window, cx| {
        dropped.update(cx, |v, cx| v.wide_drop(paths, window, cx));
    })
    .on_file_drop_exit(move |_: &FileDropEvent, window, cx| {
        if exited.update(cx, |v, _| v.wide_drag_end()) {
            window.refresh();
        }
    })
    .children(overlay)
}

impl SlashHost {
    /// The composer the cards' [`field_probe`] reads.
    pub(crate) fn track(&self, composer: &Entity<ComposerView>) {
        *self.composer.borrow_mut() = Some(composer.downgrade());
    }
}

impl Shell {
    /// Dictation's microphone (U07c3): the composer's mic button shows and
    /// captures from `audio` (tests and the shots give the fake one).
    pub fn set_audio_source(&mut self, audio: Arc<dyn AudioSource>, cx: &mut Context<Self>) {
        let rev = self.microphone().rev + 1;
        self.slash.audio = Some(Microphone {
            source: Some(audio),
            rev,
            missing: None,
        });
        let mic = self.microphone();
        for entry in self.detached_chats.values() {
            let mic = mic.clone();
            entry.view.update(cx, |v, cx| v.set_microphone(mic, cx));
        }
        cx.notify();
    }

    pub(crate) fn microphone(&mut self) -> Microphone {
        self.slash
            .audio
            .get_or_insert_with(|| Microphone {
                source: platform_audio(),
                rev: 0,
                missing: no_dictation(std::env::consts::OS),
            })
            .clone()
    }

    /// Which sessions' prompts the user can see (GF49): the one each pane
    /// shows, while the window isn't hidden.
    pub(crate) fn sync_prompt_visibility(&self, cx: &mut App) {
        let main = self.prompt_tab().filter(|_| !self.window_hidden);
        let split = self
            .split_chat_tab()
            .filter(|_| !self.window_hidden && self.split_open());
        for (shown, prompts) in [(main, &self.prompts), (split, &self.split.prompts)] {
            for (id, p) in prompts {
                p.set_visible(shown.as_deref() == Some(id), cx);
            }
        }
    }

    /// The page itself went away (U07o): a document load (the chat's
    /// `location.assign`, `ChatEffect::AssignUrl`) or a push through
    /// `RootPage`, both landing back on the chat page. PromptInput goes
    /// with it: the composer remounts on the next frame, before it binds
    /// (shell.rs's `sync_composer`, which has the window;
    /// [`claudius_composer::ComposerView::leave_page`]).
    pub(crate) fn page_gone(&mut self) {
        self.slash.page_gone = true;
    }

    /// Whether the page went away since the last call.
    pub(crate) fn take_page_gone(&mut self) -> bool {
        std::mem::take(&mut self.slash.page_gone)
    }

    /// The chat page on screen (U07n): its workspace while the route is
    /// the workspace chat, `None` on any other route
    /// ([`claudius_composer::ComposerView::set_page`]).
    pub(crate) fn chat_page(&self) -> Option<String> {
        match self.state().route() {
            Route::Workspace {
                id,
                page: WorkspacePage::Chat { .. },
            } => Some(id.clone()),
            _ => None,
        }
    }

    /// Whether a dialog that stands in for the page's blocking `confirm()`
    /// or `prompt()` is on screen: "Close all tabs", the rail's "Stop all",
    /// the workspace tile menu's.
    pub(crate) fn confirm_open(&self, cx: &App) -> bool {
        let stop_all = || {
            self.card_mounted(cx)
                && self.rail_view().is_some_and(|r| {
                    let r = r.read(cx);
                    !r.is_collapsed() && r.stop_all_dialog().is_some()
                })
        };
        let tile = || {
            let menu = self.workspace_menu();
            menu.is_some_and(|m| m.read(cx).model().dialog.is_some())
        };
        self.confirm.is_some() || stop_all() || tile()
    }

    /// Whether something modal has the main window's keys: the composer
    /// doesn't take the focus from under it (GF636).
    pub(crate) fn modal_open(&self, cx: &App) -> bool {
        let restoring =
            |v: Option<Entity<TranscriptView>>| v.is_some_and(|v| v.read(cx).restore_dialog_open());
        self.main_overlay_kind().is_some()
            || self.confirm_open(cx)
            || self.workspace_menu().is_some()
            || self.workspace_form().is_some()
            || self.file_permissions_modal().is_some()
            || self.bash_viewer().is_some()
            || restoring(self.pane_transcript(PaneId::Main, cx))
            || (self.split_open() && restoring(self.pane_transcript(PaneId::Split, cx)))
    }

    /// Whether the shown chat has a permission card up.
    pub fn permission_up(&self, cx: &gpui_kit::App) -> bool {
        self.permission_up_for_pane(crate::split_view::SplitPaneId::Primary, cx)
    }

    /// Whether `pane`'s shown chat has a permission card up (U40).
    pub fn permission_up_for_pane(
        &self,
        pane: crate::split_view::SplitPaneId,
        cx: &gpui_kit::App,
    ) -> bool {
        match pane {
            crate::split_view::SplitPaneId::Primary => self
                .prompt_tab()
                .and_then(|t| self.chat_prompts(&t))
                .is_some_and(|p| p.overlays.read(cx).permission().is_some()),
            crate::split_view::SplitPaneId::Split => self
                .split_chat_tab()
                .and_then(|t| self.split_chat_prompts(&t))
                .is_some_and(|p| p.overlays.read(cx).permission().is_some()),
        }
    }

    /// The seams the composer's slash commands reached, oldest first.
    pub fn slash_seams(&self) -> &[Seam] {
        &self.slash.seams
    }

    /// What `handleSend` reads from the page: whether SessionCard would
    /// claim `requestOpenModelPicker` (a bare `/model` / `/effort`, and
    /// `{ focus: "fast" }` for a bare `/fast`), the workspace, and zen.
    ///
    /// The card is mounted with the right rail (`!isFocus &&
    /// <BackgroundTasksPanel>`, ChatSurface.tsx:2940; here `screens.rs`'s
    /// `with_rail`), and its picker is the status line's popover (U09b). The
    /// split pane has none (`openRailModelPicker`).
    pub(crate) fn composer_host_facts(&self, pane: PaneId, cx: &gpui_kit::App) -> HostFacts {
        let picker = picker_claim(self.card_status(pane, cx).as_ref(), cx);
        HostFacts {
            picker,
            workspace_id: match pane {
                PaneId::Window(_) => self.pane(pane, cx).and_then(|p| p.workspace),
                _ => self.state.route().workspace().map(str::to_owned),
            },
            is_zen: self.state.focus() == FocusLevel::Zen,
        }
    }

    /// The status line whose picker `pane`'s SessionCard opens, while the
    /// card is mounted.
    fn card_status(
        &self,
        pane: PaneId,
        cx: &gpui_kit::App,
    ) -> Option<Entity<claudius_status::StatusLineView>> {
        match pane {
            PaneId::Main => self.status_view().filter(|_| self.card_mounted(cx)),
            PaneId::Split => None,
            PaneId::Window(_) => self.window_card_status(pane, cx),
        }
    }

    /// Whether the rail's SessionCard is mounted, its picker wired
    /// (`pickerEnabled`): its window listeners for `requestOpenModelPicker`
    /// and `OPEN_ADVISOR_PICKER_EVENT` are. Over the fixture the rail, when
    /// made, is the shown tab's (T07b2a3, `screens.rs`'s `rail_mounted`).
    fn card_mounted(&self, cx: &gpui_kit::App) -> bool {
        (!self.state.is_live_chat() || self.shown_live_chat().is_some())
            && self.prompt_tab().is_some()
            && self.state.effective_focus() == FocusLevel::Off
            && self
                .rail_view()
                .is_some_and(|r| r.read(cx).model().is_some())
    }

    /// The composer of `pane` asked for something.
    pub(crate) fn on_composer_event(
        &mut self,
        pane: PaneId,
        e: &ComposerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = match e {
            ComposerEvent::Host(h) => h,
            // The resize handle's `localStorage` write (U21c2l).
            ComposerEvent::Store(write) => {
                use claudius_composer::resize::{STORAGE_KEY, Store};
                match write {
                    Store::Set(value) => self.store.set(STORAGE_KEY, value),
                    Store::Remove => self.store.remove(STORAGE_KEY),
                }
                return;
            }
            // The goal editor's: the goal banner takes them.
            ComposerEvent::Submit { .. } | ComposerEvent::Interrupt => return,
        };
        match h.clone() {
            Host::Help { topic } => self.open_help_in(pane, topic, window, cx),
            Host::Navigate(url) if pane != PaneId::Main => match session_of(&url) {
                Some(id) => self.open_session_in(pane, &id, cx),
                None => self.open_page(pane, &url, cx),
            },
            Host::Navigate(url) => {
                // `router.push("/?…")` (`/rewind`, `/resume`, the
                // cleared-from banner's Rewind) leaves the chat page for
                // `RootPage`, which sends the browser back to the workspace
                // (R1): the chat mounts anew and boots from the URL's
                // `?session=`, and so does the composer (U07o: the push
                // unmounts PromptInput and ChatSurface with its toast). The
                // same page load (a client navigation).
                if leaves_for_the_root(&url) {
                    self.chat = None;
                    self.page_gone();
                }
                self.open_url(&url, cx)
            }
            Host::External(url) => {
                crate::link_target::open(&url, cx);
            }
            // `requestOpenModelPicker()`: opens the model picker, or keeps
            // it open.
            Host::ModelPicker { .. } => {
                let status = match pane {
                    PaneId::Main => self.status_view(),
                    _ => self.pane_status(pane, cx),
                };
                if let Some(v) = status
                    && v.read(cx).open() != Some(Popup::Model)
                {
                    v.update(cx, |v, cx| v.toggle(Popup::Model, cx));
                }
            }
            Host::Focus(level) => {
                match level {
                    Some(l) => self.state.set_focus(match l {
                        "focus" => FocusLevel::Focus,
                        "zen" => FocusLevel::Zen,
                        _ => FocusLevel::Off,
                    }),
                    None => self.state.cycle_focus(),
                }
                self.persist_ui();
                cx.notify();
            }
            Host::Theme(name) => {
                if let Some(t) = ThemeName::from_id(&name) {
                    self.set_appearance(Appearance::Fixed(t), window, cx);
                }
            }
            Host::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            // All ChatSurface overlays (`context`, `skills`, `diff`, `transcript`,
            // `status`, `rename`, `worktrees`, `output-style`, `mobile`, `cost`).
            Host::Overlay(name) => {
                if !self.open_overlay_in(pane, name, window, cx) {
                    self.slash.seams.push(Seam::Overlay(name))
                }
            }
            // `/export`'s download (U07i); any other page stays a seam.
            Host::OpenPage(url) => {
                if !(crate::download::is_download(&url) && self.download(&url, window, cx)) {
                    self.slash.seams.push(Seam::Page(url));
                }
            }
            // `OPEN_ADVISOR_PICKER_EVENT` (SessionCard.tsx:176): the
            // mounted card opens its picker (`setPickerOpen(true)`), whose
            // advisor section is the `/advisor` dialog; no card, no one
            // listens.
            Host::AdvisorPicker if pane != PaneId::Main && self.card_status(pane, cx).is_none() => {
                let text = match pane {
                    PaneId::Window(_) => WINDOW_ADVISOR,
                    _ => SPLIT_ADVISOR,
                };
                self.pane_toast(pane, text.into(), None, cx);
            }
            Host::AdvisorPicker => {
                if let Some(v) = self.card_status(pane, cx)
                    && v.read(cx).open() != Some(Popup::Model)
                {
                    v.update(cx, |v, cx| v.toggle(Popup::Model, cx));
                }
            }
            // `setGoalEditNonce(n + 1)`: the goal banner opens its editor
            // while it is mounted (`session.sessionId && !isZen`,
            // ChatSurface.tsx:2527); a later mount ignores an old nonce.
            Host::EditGoal if pane != PaneId::Main => {
                // Neither has the session header yet (GF43).
                self.pane_toast(pane, PANE_GOAL.into(), None, cx);
            }
            Host::EditGoal => {
                if self.state.focus() != FocusLevel::Zen
                    && let Some(g) = self.goal_view()
                {
                    g.update(cx, |g, cx| g.open_editor(window, cx));
                }
            }
        }
    }
}

/// Whether a pushed URL is the chat root (`/`, with any query): another
/// page than the workspace chat's.
fn leaves_for_the_root(url: &str) -> bool {
    url.split(['?', '#']).next() == Some("/")
}

/// SessionCard's claim of a bare `/fast` (SessionCard.tsx:216): the
/// status line remembers the last model list that loaded and its session
/// (`fastModelsRef`, U09g). `onChangeFast` is always wired
/// (`session.setFast`).
pub(crate) fn picker_claim(
    card: Option<&Entity<claudius_status::StatusLineView>>,
    cx: &gpui_kit::App,
) -> PickerClaim {
    card.map_or_else(PickerClaim::default, |v| PickerClaim {
        open: true,
        fast: v.read(cx).claims_fast(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_mac_has_dictation() {
        assert_eq!(super::no_dictation("macos"), None);
        for os in ["windows", "linux"] {
            assert_eq!(super::no_dictation(os), Some(super::NO_DICTATION));
        }
    }

    #[test]
    fn a_push_to_the_root_leaves_the_chat_page() {
        // `router.push("/?session=…")` (ChatSurface.tsx:1900, :2680) goes
        // through `RootPage`; a workspace page or another route doesn't.
        assert!(super::leaves_for_the_root("/?session=s1"));
        assert!(super::leaves_for_the_root("/"));
        assert!(super::leaves_for_the_root("/#x"));
        assert!(!super::leaves_for_the_root("/settings"));
        assert!(!super::leaves_for_the_root("/wks_1?session=s1"));
        assert!(!super::leaves_for_the_root(""));
    }
}
