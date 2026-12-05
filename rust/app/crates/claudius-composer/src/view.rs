//! [`ComposerView`]: the composer on screen, under the transcript, as
//! `ChatSurface.tsx` stacks it: `PromptSuggestions`, `QueueIndicator`,
//! then `PromptInput` (the frame with the `!` chip, the editor, the Queue
//! / Stop / Send buttons, and the footer's notices, hints and character
//! count).
//!
//! The editor is gpui-component's `Textarea` (IME, undo, selection, soft
//! wrap, auto-grow). The key rules run before its bindings: a keystroke
//! interceptor hands every key the composer has a rule for to
//! [`Composer::key`] while the editor has focus, and stops it when the rule
//! takes it (`preventDefault`). Every other key, and a key the rule passes
//! on (Shift+Enter's newline, a lone Escape), reaches the editor as usual.
//! With the focus elsewhere in the window, an open picker still takes its
//! keys, as its window capture listener does (U07h, [`crate::focus`]).
//!
//! Focus (U07f, [`crate::focus`]): the box takes focus on the next frame
//! when the bound session becomes ready (or another ready one is bound)
//! and when the window regains focus, unless another text field holds
//! focus (or, for the first, a permission card is up) or a window overlay
//! holds the keys (the host's [`ComposerView::set_focus_probe`]); after a
//! send, a pick or an injection; and the sudo field takes it when its card
//! shows.
//!
//! The view runs the model's [`Out`]s against its [`ComposerTarget`]: calls
//! and fetches on tasks whose results come back into the model, timers on
//! the executor's clock.
//!
//! The pickers (U07b) open over the box from [`Composer::menu`], anchored
//! to the composer's column as the TS's `absolute bottom-full` panels are:
//! the slash commands (category headers with no filter, the matched
//! characters bold), the `@` files / agents (the count, the failed
//! search's row), the `:shortcode:` emoji. The highlighted row scrolls into
//! view; a hover moves the highlight, a press picks without taking focus
//! from the editor.
//!
//! A send goes through ChatSurface's `handleSend` (U07d,
//! [`crate::dispatch`]): before it, the view reads the bound session's
//! [`SendFacts`] off its state; what a slash command asks of the host
//! leaves as a [`ComposerEvent::Host`] (the shell opens the help overlay, a
//! page, the status line's picker, ...). "Message queued." is the model's
//! [`Composer::announcement`]: GPUI has no accessibility tree yet, so the
//! polite live region is state only (nothing is drawn, as `sr-only`).
//!
//! Attachments (U07c) come in through the editor's paste hook
//! (`Textarea::on_paste`: a clipboard image or copied files, else the text
//! half, [`Composer::paste_text`]), a file dropped anywhere on the composer
//! (GPUI's `ExternalPaths` drop) and the paperclip (the platform's open
//! dialog, `prompt_for_paths`). The files are read off the UI thread and go
//! to [`Composer::ingest`]; the attached images show as chips over the box
//! (a thumbnail, `#N`, and an X that removes it and its tokens); a click
//! on one opens it over the window (`ImageLightbox`: Escape, the X or a
//! click outside it closes it). Voice dictation is a seam: no mic button
//! until U07c3.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use claudius_client::effect::{FetchOutcome, TimerId};
use claudius_gpui_theme::{ThemeName, density, fonts, hsla, icons};
use claudius_theme::chat::ChatSize;
use claudius_theme::prompt::{ComposerState, PromptColor, composer_frame};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use futures::StreamExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnchoredPositionMode, AnyElement, AnyView, App, AppContext as _, ClipboardEntry, ClipboardItem,
    Context, Div, Entity, EntityInputHandler as _, ExternalPaths, FocusHandle, Focusable as _,
    FontWeight, HighlightStyle, Hsla, Image, ImageFormat, InteractiveElement as _, IntoElement,
    Keystroke, ObjectFit, ParentElement as _, PathPromptOptions, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, StyledText, Subscription, Task,
    Window, anchored, deferred, div, img, point, px,
};
use serde_json::json;

use crate::dispatch::{Host, PickerClaim, SendFacts};
use crate::focus::{FocusAt, HostFocus, KeyPath, Pending, ReadyDeps};
use crate::intake;
use crate::model::{
    AtMenuView, Composer, EmojiMenu, Incoming, Key, Menu, Out, SessionView, SlashMenu,
};
use crate::rules::{self, HintState};
use crate::target::{ComposerTarget, SessionCall};
use crate::wide_drop::WideDrop;

mod fake_audio;
mod voice;
pub use fake_audio::FakeAudio;
pub use voice::{
    AudioSource, Capture, DEFAULT_LANGUAGE, MicLook, VoiceLink, VoiceStream, mic_look,
};

/// The editor's rows: one when empty, growing to the TS's 320 px cap.
const MAX_ROWS: usize = 12;

gpui_kit::actions!(
    claudius_composer,
    [
        /// Never dispatched: the composer's root listens for it, so
        /// [`ComposerView::mounted_in`] can ask the window's last frame
        /// whether the composer was drawn in it.
        Mounted
    ]
);

/// The host's answers for the focus frame's checks (U07f): a permission
/// card up over the chat (`[data-permission-modal]` in the document,
/// PromptInput.tsx:504), a window overlay holding the keys.
pub type FocusProbe = Rc<dyn Fn(&Window, &App) -> HostFocus>;

/// Where `window`'s focus is, for the focus rules: the box (`editor`), a
/// text field (any element under an `Input` key context: gpui-component's
/// inputs, textareas and code editors), or elsewhere.
pub fn focus_at(window: &Window, cx: &App, editor: &FocusHandle) -> FocusAt {
    focus_where(window, cx, Some(editor))
}

/// [`focus_at`] on a page with no composer drawn (`editor` `None`): a
/// text field or elsewhere.
pub fn focus_where(window: &Window, cx: &App, editor: Option<&FocusHandle>) -> FocusAt {
    let Some(focused) = window.focused(cx) else {
        return FocusAt::Elsewhere;
    };
    if editor == Some(&focused) {
        return FocusAt::Box;
    }
    if window.context_stack().iter().any(|c| c.contains("Input")) {
        FocusAt::Field
    } else {
        FocusAt::Elsewhere
    }
}

#[derive(Clone, Copy)]
struct Colors {
    foreground: Rgba,
    panel: Rgba,
    panel_2: Rgba,
    border: Rgba,
    muted: Rgba,
    accent: Rgba,
}

fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

fn icon(name: &str, size: f32, color: Hsla) -> Option<Icon> {
    icons::icon(name).map(|i| Icon::new(i).size(px(size)).text_color(color))
}

/// A hover tooltip: the TS's `title=`.
fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// A file to attach, before it is read: a clipboard image, or a path (a
/// drop, the paperclip's pick, copied files).
#[derive(Clone, Debug, PartialEq)]
pub enum Attach {
    Clipboard(Image),
    Path(PathBuf),
}

/// Reads `a` as `ingestFiles` sees it: an image's type from its name (as
/// the browser's `File.type`), its size, and its base64 when it is within
/// the limit (an oversized one isn't read).
pub fn read_attach(a: Attach) -> Incoming {
    match a {
        Attach::Clipboard(image) => {
            let size = image.bytes.len() as u64;
            Incoming::Image {
                // A pasted image is the browser's `image.png` (`.jpg`, ...).
                name: format!("image.{}", image.format.extension()),
                media_type: image.format.mime_type().to_owned(),
                size,
                data: (size <= intake::MAX_IMAGE_BYTES)
                    .then(|| intake::base64_encode(&image.bytes)),
            }
        }
        Attach::Path(path) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let is_file = std::fs::metadata(&path).map(|m| (m.is_file(), m.len()));
            match (intake::image_media_type(&name), is_file) {
                (Some(media_type), Ok((true, size))) => Incoming::Image {
                    name,
                    media_type: media_type.to_owned(),
                    size,
                    data: (size <= intake::MAX_IMAGE_BYTES)
                        .then(|| std::fs::read(&path).ok())
                        .flatten()
                        .map(|b| intake::base64_encode(&b)),
                },
                (Some(media_type), Err(_)) => Incoming::Image {
                    name,
                    media_type: media_type.to_owned(),
                    size: 0,
                    data: None,
                },
                _ => Incoming::File {
                    path: Some(path.to_string_lossy().into_owned()),
                    name,
                },
            }
        }
    }
}

/// What the composer tells its host.
#[derive(Clone, Debug, PartialEq)]
pub enum ComposerEvent {
    /// A slash command's host half (U07d).
    Host(Host),
}

/// What the host knows that `handleSend` reads: whether a model picker
/// claims a bare `/model` / `/effort` / `/fast`, and the workspace.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostFacts {
    pub picker: PickerClaim,
    pub workspace_id: Option<String>,
    /// Focus mode is at zen (`/zen` leaves it).
    pub is_zen: bool,
}

/// The composer view.
pub struct ComposerView {
    target: Arc<dyn ComposerTarget>,
    model: Composer,
    view: SessionView,
    editor: Entity<TextareaState>,
    sudo: Entity<InputState>,
    theme: ThemeName,
    applied_rev: u64,
    placeholder: &'static str,
    disabled: bool,
    /// ChatSurface's toast (`onNotice`), until the next send.
    toast: Option<String>,
    /// The keys' clock's origin (`performance.now()`'s, for the
    /// double-Escape tracker): the executor's clock, so a test's virtual
    /// time drives it.
    started: Instant,
    timers: HashMap<TimerId, Task<()>>,
    /// The become-ready effect's deps as last seen, and the focus frames
    /// queued (U07f).
    focus_deps: ReadyDeps,
    pending_focus: Pending,
    focus_probe: Option<FocusProbe>,
    /// The sudo card was drawn last frame (its field takes focus on mount).
    sudo_shown: bool,
    /// The open picker's scroll, and the row it last scrolled to.
    menu_scroll: ScrollHandle,
    scrolled_to: Option<(&'static str, usize)>,
    host: HostFacts,
    /// The host's half of `sendDisabled` ([`Self::set_send_paused`]).
    send_paused: bool,
    /// The chips' thumbnails, decoded once per image id (`None`: the
    /// payload doesn't decode, a placeholder shows).
    thumbs: HashMap<String, Option<Arc<Image>>>,
    /// The chip open in the lightbox (its image id).
    lightbox: Option<String>,
    /// The chat page the composer is on ([`Self::set_page`], U07n).
    page: Option<String>,
    /// `wideDropTarget` (U07c4): the host's chat container takes the file
    /// drops and shows [`Self::drop_overlay`]; the composer itself takes
    /// none ([`Self::set_wide_drop_target`]).
    wide_drop_target: bool,
    wide_drop: WideDrop,
    /// Dictation (U07c3, [`Self::set_voice`]): the voice routes, the
    /// microphone and `navigator.language`'s tag.
    voice_link: Option<Arc<dyn VoiceLink>>,
    audio: Option<Arc<dyn AudioSource>>,
    voice_lang: String,
    /// The open event source's reader (dropping it closes the source).
    voice_stream: Option<Task<()>>,
    /// The live microphone, and the task waiting for it then reading it.
    capture: Option<Box<dyn Capture>>,
    capture_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
    _listen: Task<()>,
}

impl gpui_kit::EventEmitter<ComposerEvent> for ComposerView {}

impl ComposerView {
    pub fn new(
        target: Arc<dyn ComposerTarget>,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = rules::placeholder(false, false);
        let editor = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, MAX_ROWS)
                .submit_on_enter(true)
                .placeholder(placeholder)
        });
        let sudo = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
        });
        let on_edit = cx.subscribe_in(&editor, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Change) {
                this.on_editor_change(window, cx);
            }
        });
        let on_sudo = cx.subscribe_in(&sudo, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.submit_sudo(window, cx);
            }
        });
        let focus = editor.read(cx).focus_handle(cx);
        let weak = cx.entity().downgrade();
        let intercept = cx.intercept_keystrokes(move |ev, window, cx| {
            let Some(view) = weak.upgrade() else { return };
            // The lightbox's window `keydown` listener: Escape closes it.
            if ev.keystroke.key == "escape" && view.read(cx).lightbox.is_some() {
                view.update(cx, |v, cx| v.close_lightbox(cx));
                cx.stop_propagation();
                return;
            }
            let mounted = view.read(cx).mounted_in(window, cx);
            let handled = match crate::focus::key_path(focus.is_focused(window), mounted) {
                KeyPath::Box => view.update(cx, |v, cx| v.on_keystroke(&ev.keystroke, window, cx)),
                KeyPath::Picker => {
                    view.update(cx, |v, cx| v.on_picker_keystroke(&ev.keystroke, window, cx))
                }
                KeyPath::None => false,
            };
            if handled {
                cx.stop_propagation();
            }
        });
        // PromptInput's window `focus` listener (U07f).
        let on_activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let mounted = this.mounted_in(window, cx);
                this.pending_focus.on_activation(mounted);
                cx.notify();
            }
        });
        // The draft still waiting on the debounce goes out when the view
        // does (the TS's unmount flush) or the app quits (its `pagehide`).
        let on_release = cx.on_release(|this: &mut Self, _| this.flush_on_exit());
        let on_quit = cx.on_app_quit(|this: &mut Self, _| {
            this.flush_on_exit();
            async {}
        });
        let mut changes = target.subscribe();
        let listen = cx.spawn_in(window, async move |this, cx| {
            while let Some(change) = changes.next().await {
                let mut mine = vec![change.session_id];
                while let Ok(more) = changes.try_recv() {
                    mine.push(more.session_id);
                }
                let ok = this.update_in(cx, |this, window, cx| {
                    if this
                        .model
                        .session_id()
                        .is_some_and(|s| mine.iter().any(|m| m == s))
                    {
                        this.on_session_change(window, cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        });
        ComposerView {
            target,
            model: Composer::new(),
            view: SessionView::default(),
            editor,
            sudo,
            theme,
            applied_rev: 0,
            placeholder,
            disabled: false,
            toast: None,
            started: cx.background_executor().now(),
            timers: HashMap::new(),
            focus_deps: ReadyDeps::default(),
            pending_focus: Pending::default(),
            focus_probe: None,
            sudo_shown: false,
            menu_scroll: ScrollHandle::new(),
            scrolled_to: None,
            host: HostFacts::default(),
            send_paused: false,
            thumbs: HashMap::new(),
            lightbox: None,
            page: None,
            wide_drop_target: false,
            wide_drop: WideDrop::default(),
            voice_link: None,
            audio: None,
            voice_lang: crate::voice::language_of(DEFAULT_LANGUAGE),
            voice_stream: None,
            capture: None,
            capture_task: None,
            _subs: vec![
                on_edit,
                on_sudo,
                intercept,
                on_activation,
                on_release,
                on_quit,
            ],
            _listen: listen,
        }
    }

    // ------------------------------------------------------------ reads

    pub fn model(&self) -> &Composer {
        &self.model
    }

    /// Keeps `/clear`'s `cleared:<id>` keys in the window's
    /// `sessionStorage` (U07k; [`Composer::set_session_storage`]).
    pub fn set_session_storage(&mut self, storage: std::sync::Arc<dyn crate::SessionStorage>) {
        self.model.set_session_storage(storage);
    }

    /// The bound session as last read.
    pub fn session(&self) -> &SessionView {
        &self.view
    }

    pub fn editor(&self) -> &Entity<TextareaState> {
        &self.editor
    }

    /// The sudo modal's password field.
    pub fn sudo_input(&self) -> &Entity<InputState> {
        &self.sudo
    }

    pub fn toast(&self) -> Option<&str> {
        self.toast.as_deref()
    }

    /// `flushPendingDraft(ref, { unloading: true })`: fire and forget.
    fn flush_on_exit(&mut self) {
        for out in self.model.unmount(true) {
            if let Out::Fetch(req) = out {
                drop(self.target.fetch(req));
            }
        }
    }

    // ----------------------------------------------------------- inputs

    /// Binds the composer to a session (the chat route's active tab), or
    /// none. The composer stays mounted across tab switches, as
    /// PromptInput does.
    pub fn set_session(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.session_id() == id {
            return;
        }
        let outs = self.model.bind(id);
        self.reread(window, cx);
        self.run(outs, window, cx);
        // Off the chat page the shell binds none: the composer unmounts.
        if id.is_none() {
            self.pending_focus.cancel();
        }
        self.follow_ready(window, cx);
    }

    /// The chat page the composer is drawn on (U07n): the workspace whose
    /// chat route shows it, `None` on any other route. ChatSurface is the
    /// page of `app/[workspaceId]/page.tsx`, keyed by the workspace (Next
    /// remounts a page whose dynamic segment changes), so leaving it for
    /// another route or another workspace unmounts PromptInput, and coming
    /// back mounts a new one: a change away from a page is
    /// [`Self::remount`]. The host calls it before [`Self::set_session`].
    pub fn set_page(&mut self, page: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.as_deref() == page {
            return;
        }
        let left = std::mem::replace(&mut self.page, page.map(str::to_owned));
        if left.is_some() {
            self.remount(window, cx);
        }
    }

    /// PromptInput unmounted and mounted anew (U07n, [`Self::set_page`]):
    /// [`Composer::remount`], and the
    /// view's own state as a new mount has it: the textarea's text, undo
    /// history and selection, the sudo field, the timers (cancelled), the
    /// toast (ChatSurface's), the lightbox, a queued focus (the become-ready
    /// effect runs again on the next bind), the picker's scroll, the
    /// thumbnails. Kept: the host's facts, its send pause and the theme.
    pub fn remount(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let outs = self.model.remount();
        self.run(outs, window, cx);
        self.timers.clear();
        self.toast = None;
        self.lightbox = None;
        self.thumbs.clear();
        self.pending_focus.cancel();
        self.focus_deps = ReadyDeps::default();
        self.menu_scroll = ScrollHandle::new();
        self.scrolled_to = None;
        // `set_value` clears the editor's undo history, as a new textarea
        // has none (`sync_editor` skips an editor already empty, and takes
        // the moved `text_rev` on the next bind).
        self.editor.update(cx, |s, cx| s.set_value("", window, cx));
        self.sudo.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    /// How the host answers the focus frame's checks (U07f; none: no
    /// card, no overlay).
    pub fn set_focus_probe(&mut self, probe: FocusProbe) {
        self.focus_probe = Some(probe);
    }

    /// The focus frames queued (U07f), for tests.
    pub fn pending_focus(&self) -> Pending {
        self.pending_focus
    }

    /// Whether the composer was drawn in `window`'s last frame (its
    /// pickers' window listeners are mounted there).
    pub fn mounted_in(&self, window: &Window, cx: &App) -> bool {
        window.is_action_available_in(&Mounted, &self.focus_handle(cx))
    }

    /// Whether an open picker has rows (its window listener takes Tab,
    /// Shift or not, ahead of ChatSurface's Shift+Tab) while the composer
    /// is mounted in `window` (U07h).
    pub fn picker_listens(&self, window: &Window, cx: &App) -> bool {
        self.model.picker_has_rows() && self.mounted_in(window, cx)
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// Clicks and keys, for tests and hosts: Send / Queue.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toast = None;
        self.refresh_facts();
        let outs = self.model.submit(&self.view);
        self.run(outs, window, cx);
    }

    /// What the host knows for the next send (the picker's claim, the
    /// workspace).
    pub fn set_host_facts(&mut self, host: HostFacts) {
        self.host = host;
    }

    /// The host's half of PromptInput's `sendDisabled`
    /// (`capBreached || session.readOnly`, ChatSurface.tsx:2923; the
    /// session's half is [`SessionView::of`]'s): the session cost cap
    /// (U07g). While either is on, Enter and Send do nothing.
    pub fn set_send_paused(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.send_paused != on {
            self.send_paused = on;
            self.on_session_change(window, cx);
        }
    }

    /// PromptInput's `sendDisabled` now.
    pub fn send_disabled(&self) -> bool {
        self.view.send_disabled
    }

    /// The bound session's [`SendFacts`], read now, with the host's.
    fn refresh_facts(&mut self) {
        let mut facts = SendFacts::default();
        if let Some(id) = self.model.session_id() {
            self.target.read(id, &mut |s| facts = SendFacts::of(s));
        }
        facts.picker = self.host.picker;
        facts.workspace_id = self.host.workspace_id.clone();
        facts.is_zen = self.host.is_zen;
        facts.is_electron = true;
        // A cosmetic pick (a bare `/color`): the clock's low bits.
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        facts.random = f64::from(nanos % 1_000_000) / 1_000_000.0;
        self.model.set_facts(facts);
    }

    /// Replaces the draft (`draftInjection`'s replace mode: a prefill, a
    /// lifted message); the replaced one is one Up press away.
    pub fn inject(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let outs = self.model.inject(text, Vec::new(), false);
        self.run(outs, window, cx);
    }

    /// `/color`'s optimistic set for the bound session (the slash
    /// command's dispatch is U07b's).
    pub fn set_prompt_color(&mut self, color: Option<PromptColor>, cx: &mut Context<Self>) {
        self.model.set_prompt_color(color);
        cx.notify();
    }

    /// The cleared-from banner's Rewind (U07j, [`Composer::rewind_cleared`]).
    pub fn rewind_cleared(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, Composer::rewind_cleared);
    }

    /// The cleared-from banner's × (U07j).
    pub fn dismiss_cleared(&mut self, cx: &mut Context<Self>) {
        self.model.dismiss_cleared();
        cx.notify();
    }

    /// The header's Clear, once confirmed (U07j, [`Composer::clear_session`]).
    pub fn clear_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, Composer::clear_session);
    }

    /// ChatSurface's `showToast(text)` from the page (U07i: an export that
    /// failed), until the next send.
    pub fn show_toast(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toast = Some(text.into());
        cx.notify();
    }

    /// `handleSend(text)` from the page (the status line's Compact,
    /// [`Composer::send_from_page`]).
    pub fn send_from_page(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_facts();
        self.act(window, cx, |m| m.send_from_page(text));
    }

    /// The Stop button.
    pub fn interrupt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let outs = self.model.interrupt();
        self.run(outs, window, cx);
    }

    // ----------------------------------------------------- attachments

    /// The editor's paste hook (`onPaste`): files (a clipboard image, copied
    /// files) are attached and the paste is taken; text goes through
    /// [`Composer::paste_text`], which may take it over with the cleaned
    /// text. `true`: the editor must not insert the clipboard's text.
    pub fn paste(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // A disabled textarea gets no paste event (the editor's own paste
        // checks too).
        if self.disabled {
            return false;
        }
        let mut files = Vec::new();
        for e in item.entries() {
            match e {
                ClipboardEntry::Image(image) => files.push(Attach::Clipboard(image.clone())),
                ClipboardEntry::ExternalPaths(p) => {
                    files.extend(p.paths().iter().cloned().map(Attach::Path));
                }
                ClipboardEntry::String(_) => {}
            }
        }
        if !files.is_empty() {
            self.attach(files, window, cx);
            return true;
        }
        let text: String = item
            .entries()
            .iter()
            .filter_map(|e| match e {
                ClipboardEntry::String(s) => Some(s.text.as_str()),
                _ => None,
            })
            .collect();
        if text.is_empty() {
            return false;
        }
        let r = self.editor.read(cx).selected_range();
        let sel = crate::model::Selection {
            start: r.start,
            end: r.end,
        };
        let o = self.model.paste_text(&text, sel);
        self.run(o.out, window, cx);
        match o.insert {
            Some(t) => {
                self.editor.update(cx, |s, cx| s.replace(t, window, cx));
                true
            }
            None => false,
        }
    }

    /// Reads `files` off the UI thread, then attaches them at the caret
    /// (`ingestFiles`).
    pub fn attach(&mut self, files: Vec<Attach>, window: &mut Window, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        let read =
            cx.background_spawn(
                async move { files.into_iter().map(read_attach).collect::<Vec<_>>() },
            );
        cx.spawn_in(window, async move |this, cx| {
            let incoming = read.await;
            this.update_in(cx, |this, window, cx| this.ingest(incoming, window, cx))
                .ok();
        })
        .detach();
    }

    /// Attaches files already read (a host that read them itself).
    pub fn ingest(&mut self, incoming: Vec<Incoming>, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.model.images().len();
        let caret = self.editor.read(cx).cursor();
        let outs = self
            .model
            .ingest(incoming, caret, &mut claudius_client::env::SystemEnv);
        self.run(outs, window, cx);
        // The image branch's `el.focus()`.
        if self.model.images().len() > before {
            let focus = self.focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    /// Files dropped on the composer.
    pub fn drop_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files = paths.paths().iter().cloned().map(Attach::Path).collect();
        self.attach(files, window, cx);
    }

    // ------------------------------------------- the whole-chat drop zone

    /// `wideDropTarget` (U07c4, PromptInput.tsx:1759): the host's chat
    /// container is the drop zone. It hands this view its file drag's
    /// moves ([`Self::wide_drag_moved`], [`Self::wide_drag_over_container`],
    /// [`Self::wide_drag_settle`]) and its drops ([`Self::wide_drop`]), and
    /// draws [`Self::drop_overlay`] over itself. The composer then takes no
    /// drop of its own and doesn't tint (the TS's inner handlers are off in
    /// that mode, :2056).
    pub fn set_wide_drop_target(&mut self, on: bool) {
        self.wide_drop_target = on;
    }

    pub fn wide_drop_target(&self) -> bool {
        self.wide_drop_target
    }

    /// A file drag moved anywhere in the window ([`WideDrop::moved`]).
    pub fn wide_drag_moved(&mut self) {
        self.wide_drop.moved();
    }

    /// The container is under the file drag ([`WideDrop::over_container`]).
    pub fn wide_drag_over_container(&mut self) {
        self.wide_drop.over_container();
    }

    /// The drag's move is over ([`WideDrop::settle`]): whether the overlay
    /// came or went.
    pub fn wide_drag_settle(&mut self) -> bool {
        self.wide_drop.settle()
    }

    /// The drag left the window: the overlay goes. Whether it showed.
    pub fn wide_drag_end(&mut self) -> bool {
        self.wide_drop.end()
    }

    /// `dragOver` (the overlay shows).
    pub fn wide_drag_over(&self) -> bool {
        self.wide_drop_target && self.wide_drop.over()
    }

    /// Files dropped on the chat container (`onDropEvt`): the overlay goes
    /// and they attach as the composer's own drop does
    /// (`ingestFilesRef.current(files)`).
    pub fn wide_drop(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.wide_drop.end();
        self.drop_paths(paths, window, cx);
        cx.notify();
    }

    /// The whole-chat drop overlay (PromptInput.tsx:1956), for the host to
    /// put over its chat container while [`Self::wide_drag_over`] and a
    /// drag is still on (`dragging`: the window's drag, which a drag
    /// leaving the window ends): an `accent/8` wash, a dashed accent frame
    /// inset 16 px left and right, and "Drop files to attach". It takes no
    /// pointer (`pointer-events-none`: no hitbox), so the container under
    /// it takes the drop.
    pub fn drop_overlay(&self, dragging: bool) -> Option<AnyElement> {
        if !(dragging && self.wide_drag_over()) {
            return None;
        }
        let c = self.colors();
        // `m-4 h-full w-full` in a centring flex box: the margins shrink
        // its width, but its height stays the container's, so the frame
        // touches the top and bottom edges.
        Some(
            div()
                .debug_selector(|| "prompt-wide-drop-overlay".into())
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(a(c.accent, 8.))
                .child(
                    div()
                        .debug_selector(|| "prompt-wide-drop-frame".into())
                        .mx(px(16.))
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(16.))
                        .border_2()
                        .border_dashed()
                        .border_color(h(c.accent))
                        .child(
                            div()
                                .debug_selector(|| "prompt-wide-drop-label".into())
                                .rounded(px(8.))
                                .bg(a(c.panel, 95.))
                                .px(px(16.))
                                .py(px(8.))
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(h(c.accent))
                                .shadow_lg()
                                .child("Drop files to attach"),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The paperclip: the platform's open dialog (files, several), then
    /// [`Self::attach`]. Cancelling attaches nothing.
    pub fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update_in(cx, |this, window, cx| {
                    this.attach(paths.into_iter().map(Attach::Path).collect(), window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// A chip's click: the image over the window.
    pub fn open_lightbox(&mut self, id: &str, cx: &mut Context<Self>) {
        self.lightbox = Some(id.to_owned());
        cx.notify();
    }

    pub fn close_lightbox(&mut self, cx: &mut Context<Self>) {
        if self.lightbox.take().is_some() {
            cx.notify();
        }
    }

    /// The image id the lightbox shows.
    pub fn lightbox(&self) -> Option<&str> {
        self.lightbox.as_deref()
    }

    /// A chip's X.
    pub fn remove_image(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let id = id.to_owned();
        self.act(window, cx, |m| m.remove_image(&id));
    }

    fn act(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Composer) -> Vec<Out>,
    ) {
        let outs = f(&mut self.model);
        self.run(outs, window, cx);
    }

    /// The bound session as the composer reads it, with the host's half
    /// of `sendDisabled`.
    fn read_view(&self) -> SessionView {
        let mut view = SessionView::default();
        if let Some(id) = self.model.session_id() {
            self.target.read(id, &mut |s| view = SessionView::of(s));
        }
        view.send_disabled |= self.send_paused;
        view
    }

    fn reread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view = self.read_view();
        let outs = self.model.observe(&self.view);
        self.run(outs, window, cx);
    }

    /// The bound session changed: re-reads it, and redraws only when what
    /// the composer shows of it changed. A streaming reply changes nothing
    /// here, and redrawing on each of its snapshots (up to 60 a second)
    /// would be wasted work. The pickers read the cwd and the init's
    /// command names off the same [`SessionView`], so they follow it here
    /// too ([`Composer::observe`]).
    fn on_session_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.read_view();
        if view != self.view {
            self.view = view;
            let outs = self.model.observe(&self.view);
            self.run(outs, window, cx);
            self.follow_ready(window, cx);
        }
    }

    /// The become-ready effect (PromptInput.tsx:484): re-run when the
    /// bound session or its `ready` changed.
    fn follow_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = ReadyDeps {
            session_id: self.model.session_id().map(str::to_owned),
            ready: self.view.ready,
        };
        let before = std::mem::replace(&mut self.focus_deps, now);
        let at = focus_at(window, cx, &self.focus_handle(cx));
        self.pending_focus
            .on_ready_deps(&before, &self.focus_deps, at);
        if self.pending_focus.any() {
            cx.notify();
        }
    }

    /// The queued focus frames, at the frame (the view's render): the box
    /// takes focus when one of them still holds.
    fn land_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending = std::mem::take(&mut self.pending_focus);
        if !pending.any() {
            return;
        }
        let editor = self.focus_handle(cx);
        let at = focus_at(window, cx, &editor);
        let host = self
            .focus_probe
            .as_ref()
            .map_or_else(HostFocus::default, |p| p(window, cx));
        let disabled = self.model.input_disabled(&self.view);
        if pending.lands(at, host, disabled) {
            window.focus(&editor, cx);
        }
    }

    fn now_ms(&self, cx: &App) -> f64 {
        let now = cx.background_executor().now();
        now.saturating_duration_since(self.started).as_secs_f64() * 1000.0
    }

    /// The keystroke as the TS's `KeyboardEvent` reads it, for the keys a
    /// composer rule looks at.
    fn key_of(ks: &Keystroke) -> Option<Key> {
        let m = &ks.modifiers;
        let key = match ks.key.as_str() {
            "enter" => "Enter",
            "up" => "ArrowUp",
            "down" => "ArrowDown",
            "escape" => "Escape",
            "tab" => "Tab",
            "c" if m.control => "c",
            _ => return None,
        };
        Some(Key {
            key: key.into(),
            code: if key == "c" {
                "KeyC".into()
            } else {
                String::new()
            },
            ctrl: m.control,
            meta: m.platform,
            alt: m.alt,
            shift: m.shift,
        })
    }

    /// A key while the focus is elsewhere in the composer's window (U07h):
    /// the open picker's window listener ([`Composer::picker_key`]).
    /// `true` when it took the key.
    fn on_picker_keystroke(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(k) = Self::key_of(ks) else {
            return false;
        };
        let sel = self.editor.update(cx, |s, _| s.selected_range());
        let sel = crate::model::Selection {
            start: sel.start,
            end: sel.end,
        };
        let Some(outcome) = self.model.picker_key(&k, sel) else {
            return false;
        };
        self.run(outcome.out, window, cx);
        outcome.handled
    }

    fn on_keystroke(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(k) = Self::key_of(ks) else {
            return false;
        };
        let key = k.key.as_str();
        let (sel, composing) = self.editor.update(cx, |s, cx| {
            let r = s.selected_range();
            let composing = s.marked_text_range(window, cx).is_some();
            (r, composing)
        });
        let sel = crate::model::Selection {
            start: sel.start,
            end: sel.end,
        };
        let now = self.now_ms(cx);
        if key == "Enter" {
            self.refresh_facts();
        }
        let outcome = self.model.key(&k, sel, &self.view, now, composing);
        let mut handled = outcome.handled;
        self.toast = if outcome.out.iter().any(|o| {
            matches!(
                o,
                Out::Call {
                    call: SessionCall::Send { .. },
                    ..
                }
            )
        }) {
            None
        } else {
            self.toast.take()
        };
        self.run(outcome.out, window, cx);
        if let Some(forward) = outcome.move_focus {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            handled = true;
        }
        handled
    }

    /// A picker row pressed: it picks at the editor's caret.
    fn pick_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let caret = self.editor.update(cx, |s, _| s.selected_range().start);
        let outs = self.model.menu_pick(index, caret);
        self.run(outs, window, cx);
    }

    fn on_editor_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (value, caret, composing) = self.editor.update(cx, |s, cx| {
            let composing = s.marked_text_range(window, cx).is_some();
            (s.value(), s.cursor(), composing)
        });
        let outs = self.model.edited(&value, caret, composing);
        self.run(outs, window, cx);
    }

    fn submit_sudo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.sudo.read(cx).value().to_string();
        // Drop it from the field at once; only the request carries it.
        self.sudo.update(cx, |s, cx| s.set_value("", window, cx));
        let outs = self.model.sudo_submit(&password);
        self.run(outs, window, cx);
    }

    /// Applies the model's own text writes and the editor's props.
    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rev = self.model.text_rev();
        if rev != self.applied_rev {
            self.applied_rev = rev;
            let value = self.model.value().to_owned();
            let caret = self.model.caret();
            self.editor.update(cx, |s, cx| {
                if s.value().as_ref() != value {
                    s.set_value(value, window, cx);
                }
                s.set_selected_range(caret..caret, cx);
            });
        }
        let disabled = self.model.input_disabled(&self.view);
        if disabled != self.disabled {
            self.disabled = disabled;
            self.editor.update(cx, |s, cx| s.set_disabled(disabled, cx));
        }
        let placeholder = rules::placeholder(self.view.ready, self.view.pending);
        if placeholder != self.placeholder {
            self.placeholder = placeholder;
            self.editor
                .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        }
    }

    /// Runs what the model asked for.
    fn run(&mut self, outs: Vec<Out>, window: &mut Window, cx: &mut Context<Self>) {
        for out in outs {
            match out {
                Out::Call { token, call } => {
                    let Some(id) = self.model.session_id().map(str::to_owned) else {
                        // `useSession`'s unbound answers.
                        if let Some(t) = token {
                            let v = match call {
                                SessionCall::Send { .. } => {
                                    json!({"ok": false, "error": "no session"})
                                }
                                _ => serde_json::Value::Null,
                            };
                            let more = self.model.call_resolved(t, Some(v), epoch_ms());
                            self.run(more, window, cx);
                        }
                        continue;
                    };
                    let rx = self.target.call(&id, call);
                    if let Some(t) = token {
                        cx.spawn_in(window, async move |this, cx| {
                            let v = rx.await.ok();
                            this.update_in(cx, |this, window, cx| {
                                let more = this.model.call_resolved(t, v, epoch_ms());
                                this.run(more, window, cx);
                            })
                            .ok();
                        })
                        .detach();
                    }
                }
                Out::Fetch(req) => {
                    let id = req.id;
                    let rx = self.target.fetch(req);
                    cx.spawn_in(window, async move |this, cx| {
                        let outcome = rx
                            .await
                            .unwrap_or_else(|_| FetchOutcome::Failed("aborted".into()));
                        this.update_in(cx, |this, window, cx| {
                            let more = this.model.fetch_settled(id, &outcome);
                            this.run(more, window, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::SetTimer { id, ms } => {
                    let delay = Duration::from_secs_f64(ms.max(0.0) / 1000.0);
                    let task = cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(delay).await;
                        this.update_in(cx, |this, window, cx| {
                            this.timers.remove(&id);
                            let more = this.model.timer_fired(id);
                            this.run(more, window, cx);
                        })
                        .ok();
                    });
                    self.timers.insert(id, task);
                }
                Out::ClearTimer { id } => {
                    self.timers.remove(&id);
                }
                Out::Notice(msg) => self.toast = Some(msg),
                Out::Host(h) => cx.emit(ComposerEvent::Host(h)),
                Out::Voice(v) => self.run_voice(v, window, cx),
            }
        }
        if self.model.take_focus_request() {
            self.pending_focus.on_action();
        }
        self.sync_editor(window, cx);
        cx.notify();
    }

    // ----------------------------------------------------------- render

    fn colors(&self) -> Colors {
        let p = Tokens::of(self.theme).palette;
        Colors {
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        }
    }

    fn suggestions(&self, c: &Colors, text: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.view.suggestions.is_empty() {
            return None;
        }
        let chips = self.view.suggestions.iter().enumerate().map(|(i, s)| {
            let pick = s.clone();
            div()
                .id(("suggestion", i))
                .debug_selector(move || format!("composer-suggestion-{i}"))
                .max_w_full()
                .truncate()
                .rounded_full()
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel_2))
                .px(px(12.))
                .py(px(4.))
                .text_size(px(text * 0.86))
                .text_color(h(c.foreground))
                .hover(|d| d.bg(h(c.panel)))
                .cursor_pointer()
                .child(s.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    let pick = pick.clone();
                    this.refresh_facts();
                    this.act(window, cx, |m| m.pick_suggestion(&pick));
                }))
        });
        Some(
            div()
                .debug_selector(|| "composer-suggestions".into())
                .w_full()
                .pb(px(8.))
                .child(
                    div()
                        .mb(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(text * 0.71))
                        .text_color(h(c.muted))
                        .children(icon("Sparkles", 12., h(c.muted)))
                        .child("SUGGESTED FOLLOW-UPS"),
                )
                .child(div().flex().flex_wrap().gap(px(6.)).children(chips))
                .into_any_element(),
        )
    }

    fn queue_button(
        &self,
        id: (&'static str, usize),
        icon_name: &str,
        label: &str,
        enabled: bool,
        c: &Colors,
    ) -> gpui_kit::Stateful<Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(4.))
            .px(px(6.))
            .py(px(2.))
            .text_size(px(10.))
            .text_color(h(c.muted))
            .children(icon(icon_name, 12., h(c.muted)))
            .child(label.to_uppercase())
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(h(c.panel_2)).text_color(h(c.foreground)))
            })
            .when(!enabled, |d| d.opacity(0.3))
    }

    fn queue_strip(&self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let queue = &self.view.queue;
        let sdk = self.view.sdk_queued_turns;
        if queue.is_empty() && sdk == 0.0 {
            return None;
        }
        let n = queue.len();
        let header = (!queue.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(10.))
                .text_color(h(c.muted))
                .children(icon("Hourglass", 12., h(c.muted)))
                .child(rules::QUEUE_HEADER.to_uppercase())
                .when(n > 1, |d| {
                    d.child(
                        div()
                            .id("queue-send-all-now")
                            .debug_selector(|| "queue-send-all-now".into())
                            .ml(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .underline()
                            .cursor_pointer()
                            .hover(|d| d.text_color(h(c.foreground)))
                            .children(icon("Send", 12., h(c.muted)))
                            .child(rules::SEND_ALL_NOW)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.act(window, cx, Composer::queue_send_all);
                            })),
                    )
                })
        });
        let rows = queue.iter().enumerate().map(|(i, q)| {
            let (e1, e2, up, down, now, rm) = (
                q.id.clone(),
                q.id.clone(),
                q.id.clone(),
                q.id.clone(),
                q.id.clone(),
                q.id.clone(),
            );
            div()
                .debug_selector(move || format!("queue-item-{i}"))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_dashed()
                .border_color(h(c.border))
                .bg(a(c.panel, 40.))
                .px(px(8.))
                .py(px(4.))
                .text_size(px(12.))
                .child(
                    div()
                        .id(("queue-text", i))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(h(c.muted))
                        .hover(|d| d.text_color(h(c.foreground)))
                        .cursor_text()
                        .child(q.text.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let id = e1.clone();
                            this.act(window, cx, |m| m.queue_edit(&id));
                        })),
                )
                .child(
                    self.queue_button(("queue-up", i), "ArrowUp", "Up", i > 0, c)
                        .debug_selector(move || format!("queue-up-{i}"))
                        .when(i > 0, |d| {
                            d.on_click(cx.listener(move |this, _, window, cx| {
                                let id = up.clone();
                                this.act(window, cx, |m| m.queue_move(&id, -1.0));
                            }))
                        }),
                )
                .child(
                    self.queue_button(("queue-down", i), "ArrowDown", "Down", i + 1 < n, c)
                        .debug_selector(move || format!("queue-down-{i}"))
                        .when(i + 1 < n, |d| {
                            d.on_click(cx.listener(move |this, _, window, cx| {
                                let id = down.clone();
                                this.act(window, cx, |m| m.queue_move(&id, 1.0));
                            }))
                        }),
                )
                .child(
                    self.queue_button(("queue-now", i), "Send", "Send now", true, c)
                        .debug_selector(move || format!("queue-send-now-{i}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let id = now.clone();
                            this.act(window, cx, |m| m.queue_send_now(&id));
                        })),
                )
                .child(
                    self.queue_button(("queue-edit", i), "Pencil", "Edit", true, c)
                        .debug_selector(move || format!("queue-edit-{i}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let id = e2.clone();
                            this.act(window, cx, |m| m.queue_edit(&id));
                        })),
                )
                .child(
                    self.queue_button(("queue-remove", i), "X", "Remove", true, c)
                        .debug_selector(move || format!("queue-remove-{i}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let id = rm.clone();
                            this.act(window, cx, |m| m.queue_remove(&id));
                        })),
                )
        });
        let amber = step("amber-500");
        let sdk_row = (sdk > 0.0).then(|| {
            div()
                .debug_selector(|| "sdk-queued-turns".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_dashed()
                .border_color(a(amber, 30.))
                .bg(a(amber, 10.))
                .px(px(8.))
                .py(px(4.))
                .text_size(px(10.))
                .text_color(h(step("amber-200")))
                .children(icon("CornerDownRight", 12., h(step("amber-200"))))
                .child(rules::sdk_queued_turns_label(sdk).to_uppercase())
        });
        Some(
            div()
                .debug_selector(|| "queue-indicator".into())
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.))
                .pb(px(8.))
                .children(header)
                .children(rows)
                .children(sdk_row)
                .into_any_element(),
        )
    }

    fn footer(&self, c: &Colors, text: f32, cx: &mut Context<Self>) -> Div {
        let muted70 = a(c.muted, 70.);
        let amber = h(step("amber-400"));
        let left: AnyElement = if let Some(n) = self.model.send_failed_notice() {
            div()
                .debug_selector(|| "composer-send-failed-notice".into())
                .text_color(amber)
                .child(n.to_owned())
                .into_any_element()
        } else if let Some(n) = self.model.invisible_notice() {
            div()
                .debug_selector(|| "composer-invisible-notice".into())
                .child(n.to_owned())
                .into_any_element()
        } else if let Some(n) = self.model.voice().footer_notice() {
            self.voice_notice(n, text, cx).into_any_element()
        } else if let Some((hint, state)) = self.model.hint() {
            match state {
                HintState::Active => div()
                    .id("composer-hint")
                    .debug_selector(|| "composer-keyword-hint-active".into())
                    .flex()
                    .gap(px(4.))
                    .text_color(h(c.accent))
                    .cursor_pointer()
                    .child(hint.label)
                    .child(div().text_color(muted70).child("\u{b7} ignore"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.model.dismiss_hint();
                        cx.notify();
                    }))
                    .into_any_element(),
                HintState::Ignored => div()
                    .id("composer-hint")
                    .debug_selector(|| "composer-keyword-hint-ignored".into())
                    .flex()
                    .gap(px(4.))
                    .text_color(h(c.muted))
                    .cursor_pointer()
                    .child(hint.ignored_label.unwrap_or_default())
                    .child(div().text_color(muted70).child("\u{b7} undo"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.model.restore_hint();
                        cx.notify();
                    }))
                    .into_any_element(),
            }
        } else {
            let queued = self.view.queue.len();
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(rules::queue_hint(self.view.pending, queued))
                .when(self.view.pending && queued > 0, |d| {
                    d.child(
                        div()
                            .id("composer-send-now-hint")
                            .debug_selector(|| "composer-queue-send-now-hint".into())
                            .text_color(h(c.muted))
                            .underline()
                            .cursor_pointer()
                            .hover(|d| d.text_color(h(c.foreground)))
                            .child(rules::SEND_NOW_HINT)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.act(window, cx, Composer::queue_send_all);
                            })),
                    )
                })
                .into_any_element()
        };
        let images = self.model.images().len();
        div()
            .debug_selector(|| "composer-footer".into())
            .mt(px(6.))
            .px(px(4.))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(text * 0.79))
            .text_color(muted70)
            .child(left)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(images > 0, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .children(icon("ImageIcon", text * 0.79 * 1.1, muted70))
                                .child(images.to_string()),
                        )
                    })
                    .child(
                        div()
                            .debug_selector(|| "composer-chars".into())
                            .font_family(fonts::MONO)
                            .child(format!("{} chars", rules::utf16_len(self.model.value()))),
                    ),
            )
    }

    fn sudo_modal(&self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cmd = self.model.sudo_prompt()?.to_owned();
        let running = self.model.bash_running();
        Some(
            div()
                .debug_selector(|| "composer-sudo-modal".into())
                .mb(px(8.))
                .w_full()
                .rounded(px(16.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel))
                .p(px(16.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Run with sudo"),
                )
                .child(
                    div()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel_2))
                        .px(px(8.))
                        .py(px(6.))
                        .font_family(fonts::MONO)
                        .text_size(px(12.))
                        .text_color(h(c.foreground))
                        .child(cmd),
                )
                .child(Input::new(&self.sudo).disabled(running))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("composer-sudo-cancel")
                                .px(px(12.))
                                .py(px(4.))
                                .text_size(px(14.))
                                .text_color(h(c.muted))
                                .cursor_pointer()
                                .child("Cancel")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.model.sudo_cancel();
                                    this.sudo.update(cx, |s, cx| s.set_value("", window, cx));
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("composer-sudo-run")
                                .debug_selector(|| "composer-sudo-run".into())
                                .px(px(12.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(h(c.border))
                                .bg(a(step("amber-500"), 15.))
                                .text_size(px(14.))
                                .text_color(h(step("amber-300")))
                                .cursor_pointer()
                                .child(if running { "Running\u{2026}" } else { "Run" })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_sudo(window, cx);
                                })),
                        ),
                )
                .child(
                    div().text_size(px(11.)).text_color(h(c.muted)).child(
                        "The password is sent once over a local request and never persisted.",
                    ),
                )
                .into_any_element(),
        )
    }

    fn frame(&self, c: &Colors, text: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let tokens = Tokens::of(self.theme);
        let bash = self.model.is_bash_mode();
        let focused = self.focus_handle(cx).is_focused(window);
        let state = ComposerState {
            prompt_color: self.model.prompt_color(),
            wide_drop_target: self.wide_drop_target,
            drag_over: false,
            bash_mode: bash,
            focused,
        };
        let frame = composer_frame(&tokens, &state);
        // `!wideDropTarget && dragOver` (PromptInput.tsx:2078): the frame's
        // drag-over background.
        let drag_bg = composer_frame(
            &tokens,
            &ComposerState {
                drag_over: true,
                ..state
            },
        )
        .background;
        let wide = self.wide_drop_target;
        let pending = self.view.pending;
        let send_disabled = self.model.send_button_disabled(&self.view);
        let amber400 = h(step("amber-400"));
        let chip = bash.then(|| {
            div()
                .debug_selector(|| "composer-bash-chip".into())
                .h(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(a(step("amber-500"), 10.))
                .px(px(8.))
                .font_family(fonts::MONO)
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(amber400)
                .when(self.model.bash_running(), |d| {
                    d.children(icon("Hourglass", 12., amber400))
                })
                .child("BASH")
        });
        let weak = cx.entity().downgrade();
        let editor = Textarea::new(&self.editor)
            .appearance(false)
            .disabled(self.disabled)
            .on_paste(move |item, window, cx| {
                weak.update(cx, |v, cx| v.paste(item, window, cx))
                    .unwrap_or(false)
            });
        let editor = if bash {
            editor.font_family(fonts::MONO).text_size(px(text * 0.93))
        } else {
            editor.text_size(px(text))
        };
        let queue_btn = pending.then(|| {
            div()
                .id("composer-queue")
                .debug_selector(|| "composer-queue".into())
                .h(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded_full()
                .border_1()
                .border_color(h(c.border))
                .bg(a(c.accent, 15.))
                .px(px(12.))
                .text_size(px(12.))
                .text_color(h(c.accent))
                .children(icon("Hourglass", 14., h(c.accent)))
                .child("Queue")
                .when(send_disabled, |d| d.opacity(0.4))
                .when(!send_disabled, |d| {
                    d.cursor_pointer()
                        .hover(|d| d.bg(a(c.accent, 25.)))
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                })
        });
        let end_btn = if pending {
            div()
                .id("composer-interrupt")
                .debug_selector(|| "composer-interrupt".into())
                .size(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(a(step("red-500"), 90.))
                .cursor_pointer()
                .hover(|d| d.bg(h(step("red-500"))))
                .children(icon("Square", 14., gpui_kit::white()))
                .on_click(cx.listener(|this, _, window, cx| this.interrupt(window, cx)))
        } else {
            div()
                .id("composer-send")
                .debug_selector(|| "composer-send".into())
                .size(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(h(c.accent))
                .children(icon("ArrowUp", 16., gpui_kit::white()))
                .when(send_disabled, |d| d.opacity(0.4))
                .when(!send_disabled, |d| {
                    d.cursor_pointer()
                        .hover(|d| d.opacity(0.9))
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                })
        };
        div()
            .debug_selector(|| "composer-frame".into())
            .flex()
            .items_end()
            .gap(px(8.))
            .rounded(px(16.))
            .border_1()
            .border_color(h(frame.border))
            .bg(h(frame.background))
            .when(!wide, |d| {
                d.drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(h(drag_bg)))
            })
            .px(px(12.))
            .py(px(8.))
            .children(chip)
            .child(
                div()
                    .id("composer-attach")
                    .debug_selector(|| "composer-attach".into())
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(h(c.panel)))
                    .children(icon("Paperclip", 16., h(c.muted)))
                    // PromptInput.tsx:2097.
                    .tooltip(tip(
                        "Attach file \u{2014} images embed inline, other files are \
                                  inserted as @path mentions"
                            .into(),
                    ))
                    .on_click(cx.listener(|this, _, window, cx| this.pick_files(window, cx))),
            )
            .child(
                div()
                    .debug_selector(|| "composer-input".into())
                    .flex_1()
                    .min_w_0()
                    .text_color(h(c.foreground))
                    .line_height(gpui_kit::relative(1.7))
                    .child(editor),
            )
            .children(self.mic_button(cx))
            .children(queue_btn)
            .child(end_btn)
    }
}

/// `Date.now()`.
fn epoch_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

impl ComposerView {
    /// The open picker, over the column (`absolute bottom-full left-0
    /// right-0 mb-2`, painted above the transcript).
    fn menu(&mut self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.model.menu()?;
        // `scrollIntoView({ block: "nearest" })` when the highlight moves.
        let (kind, hi, child) = match &menu {
            Menu::Slash(m) => ("slash", m.hi, m.hi + 1),
            Menu::At(m) => ("at", m.hi, m.hi + 1 + usize::from(m.error.is_some())),
            Menu::Emoji(m) => ("emoji", m.hi, m.hi + 1),
        };
        if self.scrolled_to != Some((kind, hi)) {
            self.scrolled_to = Some((kind, hi));
            self.menu_scroll.scroll_to_item(child);
        }
        let (id, max_h, body) = match menu {
            Menu::Slash(m) => ("composer-slash-picker", 384., self.slash_menu(m, c, cx)),
            Menu::At(m) => ("composer-at-picker", 288., self.at_menu(m, c, cx)),
            Menu::Emoji(m) => ("composer-emoji-picker", 288., self.emoji_menu(m, c, cx)),
        };
        Some(
            deferred(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .occlude()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_full()
                    .mb(px(8.))
                    .max_h(px(max_h))
                    .overflow_y_scroll()
                    .track_scroll(&self.menu_scroll)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel))
                    .p(px(4.))
                    .shadow_2xl()
                    .text_color(h(c.foreground))
                    .children(body),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// A row: hover highlights, a press picks (the editor keeps focus).
    fn menu_row(
        &self,
        id: (&'static str, usize),
        i: usize,
        selected: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<Div> {
        div()
            .id(id)
            .w_full()
            .flex()
            .gap(px(8.))
            .rounded(px(6.))
            .px(px(8.))
            .when(selected, |d| d.bg(h(c.panel_2)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.model.menu_hover(i);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.pick_row(i, window, cx);
                }),
            )
    }

    /// The `❯` that marks the selected row (CC 2.1.290).
    fn pointer(selected: bool, c: &Colors) -> Div {
        div()
            .w(px(10.))
            .flex_none()
            .flex()
            .justify_center()
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(h(c.accent))
            .child(if selected { "\u{276f}" } else { "" })
    }

    fn slash_menu(&self, m: SlashMenu, c: &Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let header = div()
            .px(px(8.))
            .pb(px(4.))
            .pt(px(6.))
            .text_size(px(10.))
            .text_color(h(c.muted))
            .child(crate::slash::HEADER.to_uppercase())
            .into_any_element();
        let rows = m.rows.into_iter().enumerate().map(|(i, row)| {
            let selected = i == m.hi;
            let s = &row.suggestion;
            let (fg, bg, icon_name) = match s.handler {
                crate::slash::Handler::Native => {
                    (h(step("emerald-300")), a(step("emerald-500"), 10.), "Zap")
                }
                crate::slash::Handler::Sdk => (h(step("sky-300")), a(step("sky-500"), 10.), "Cpu"),
                crate::slash::Handler::External => (h(c.muted), h(c.panel_2), "ExternalLink"),
            };
            let mut text = String::new();
            let mut bold = Vec::new();
            for (piece, b) in &row.name {
                if *b {
                    bold.push((
                        text.len()..text.len() + piece.len(),
                        HighlightStyle {
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..HighlightStyle::default()
                        },
                    ));
                }
                text.push_str(piece);
            }
            let category = row.header.map(|label| {
                div()
                    .mt(px(4.))
                    .px(px(8.))
                    .py(px(2.))
                    .text_size(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(a(c.muted, 80.))
                    .child(label.to_uppercase())
            });
            let name = div()
                .flex()
                .font_family(fonts::MONO)
                .text_size(px(14.))
                .child(div().text_color(h(c.accent)).child("/"))
                .child(StyledText::new(text).with_highlights(bold));
            let line = div()
                .flex()
                .items_baseline()
                .gap(px(8.))
                .child(name)
                .children(s.args_hint.clone().map(|hint| {
                    div()
                        .font_family(fonts::MONO)
                        .text_size(px(10.))
                        .text_color(h(c.muted))
                        .child(hint)
                }))
                .when(s.builtin, |d| {
                    d.child(
                        div()
                            .debug_selector(|| "composer-slash-builtin-badge".into())
                            .rounded(px(4.))
                            .bg(h(c.panel_2))
                            .px(px(4.))
                            .py(px(2.))
                            .text_size(px(9.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(h(c.muted))
                            .child(crate::slash::BUILTIN_BADGE.to_uppercase()),
                    )
                });
            div()
                .children(category)
                .child(
                    self.menu_row(("slash-row", i), i, selected, c, cx)
                        .debug_selector(move || format!("composer-slash-row-{i}"))
                        .items_start()
                        .py(px(6.))
                        .child(Self::pointer(selected, c).mt(px(2.)))
                        .child(
                            div()
                                .mt(px(2.))
                                .size(px(16.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .bg(bg)
                                .children(icon(icon_name, 10., fg)),
                        )
                        .child(
                            div().flex_1().min_w_0().child(line).child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(h(c.muted))
                                    .child(s.description.clone()),
                            ),
                        ),
                )
                .into_any_element()
        });
        std::iter::once(header).chain(rows).collect()
    }

    fn at_menu(&self, m: AtMenuView, c: &Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(8.))
            .py(px(4.))
            .text_size(px(10.))
            .text_color(h(c.muted))
            .child(crate::mention::HEADER.to_uppercase())
            .child(
                div()
                    .debug_selector(|| "composer-at-count".into())
                    .child(m.count.to_uppercase()),
            )
            .into_any_element();
        let error = m.error.map(|e| {
            div()
                .debug_selector(|| "composer-at-search-error".into())
                .px(px(8.))
                .py(px(4.))
                .text_size(px(12.))
                .text_color(h(step("red-300")))
                .child(e)
                .into_any_element()
        });
        let rows = m.rows.into_iter().enumerate().map(|(i, item)| {
            let selected = i == m.hi;
            self.menu_row(("at-row", i), i, selected, c, cx)
                .debug_selector(move || format!("composer-at-row-{i}"))
                .items_center()
                .py(px(4.))
                .text_size(px(12.))
                .child(Self::pointer(selected, c))
                .children(icon(item.icon(), 12., h(c.muted)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::MONO)
                        .child(item.label().to_owned()),
                )
                .children(item.aside().map(|aside| {
                    div()
                        .ml_auto()
                        .min_w_0()
                        .truncate()
                        .pl(px(8.))
                        .text_size(px(10.))
                        .text_color(h(c.muted))
                        .child(aside.to_owned())
                }))
                .into_any_element()
        });
        std::iter::once(header).chain(error).chain(rows).collect()
    }

    fn emoji_menu(&self, m: EmojiMenu, c: &Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(8.))
            .py(px(4.))
            .text_size(px(10.))
            .text_color(h(c.muted))
            .child(crate::emoji::HEADER.to_uppercase())
            .child(m.count.to_uppercase())
            .into_any_element();
        let rows = m.rows.into_iter().enumerate().map(|(i, (name, emoji))| {
            self.menu_row(("emoji-row", i), i, i == m.hi, c, cx)
                .debug_selector(move || format!("composer-emoji-row-{i}"))
                .items_center()
                .py(px(4.))
                .text_size(px(12.))
                .child(div().text_size(px(16.)).line_height(px(16.)).child(emoji))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::MONO)
                        .text_color(h(c.muted))
                        .child(format!(":{name}:")),
                )
                .into_any_element()
        });
        std::iter::once(header).chain(rows).collect()
    }
}

impl Render for ComposerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The sudo card's field takes focus on mount (PromptInput.tsx:2507,
        // an effect: this frame), then the queued focus frames land.
        let sudo_up = self.model.sudo_prompt().is_some();
        if sudo_up && !self.sudo_shown {
            let f = self.sudo.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        }
        self.sudo_shown = sudo_up;
        self.land_focus(window, cx);
        let c = self.colors();
        let (col, text) = density::chat_column(window.viewport_size().width, ChatSize::default());
        let text = f32::from(text);
        let column = |d: Div| d.w_full().max_w(col).mx_auto();
        let suggestions = self.suggestions(&c, text, cx);
        let queue = self.queue_strip(&c, cx);
        let toast = self.toast.clone().map(|t| {
            div()
                .debug_selector(|| "composer-toast".into())
                .mb(px(6.))
                .px(px(4.))
                .text_size(px(12.))
                .text_color(h(c.muted))
                .child(t)
        });
        let sudo = self.sudo_modal(&c, cx);
        let menu = self.menu(&c, cx);
        if menu.is_none() {
            self.scrolled_to = None;
        }
        let frame = self.frame(&c, text, window, cx);
        let footer = self.footer(&c, text, cx);
        let chips = self.chips(&c, cx);
        let lightbox = self.lightbox_view(window, cx);
        let wide = self.wide_drop_target;
        div()
            .id("composer")
            .debug_selector(|| "composer".into())
            .on_action(|_: &Mounted, _, _| {})
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            // Without the host's whole-chat drop zone (U07c4) the composer
            // is the drop target (PromptInput.tsx:2060): a drop attaches
            // (the frame tints while a file drag is over it).
            .when(!wide, |d| {
                d.on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                    this.drop_paths(paths, window, cx);
                }))
            })
            .children(suggestions.map(|s| column(div().px(px(16.))).child(s)))
            .children(queue.map(|q| column(div().px(px(16.))).child(q)))
            .child(
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel))
                    .px(px(16.))
                    .py(px(12.))
                    .child(
                        column(div().relative())
                            .children(toast)
                            .children(sudo)
                            .children(chips)
                            .children(lightbox)
                            .child(frame)
                            .children(menu)
                            .child(footer),
                    ),
            )
    }
}

impl ComposerView {
    /// The attached images over the box (PromptInput.tsx:1972): a 56 px
    /// thumbnail each with its X and `#N`, then "N image(s) attached".
    fn chips(&mut self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let images = self.model.images().to_vec();
        self.thumbs
            .retain(|id, _| images.iter().any(|im| im.id == *id));
        if images.is_empty() {
            return None;
        }
        let n = images.len();
        let red400 = h(step("red-400"));
        let chips = images.into_iter().enumerate().map(|(i, im)| {
            let thumb = self
                .thumbs
                .entry(im.id.clone())
                .or_insert_with(|| {
                    let format = ImageFormat::from_mime_type(&im.media_type)?;
                    let bytes = intake::base64_decode(&im.data)?;
                    Some(Arc::new(Image::from_bytes(format, bytes)))
                })
                .clone();
            let ordinal = rules::num_text(im.ordinal);
            let id = im.id.clone();
            let zoom = im.id.clone();
            let picture = match thumb {
                Some(t) => img(t)
                    .size(px(56.))
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => div()
                    .size(px(56.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(icon("ImageIcon", 20., h(c.muted)))
                    .into_any_element(),
            };
            div()
                .debug_selector(move || format!("composer-image-{i}"))
                .relative()
                .child(
                    div()
                        .id(("composer-image-zoom", i))
                        .debug_selector(move || format!("composer-image-zoom-{i}"))
                        .overflow_hidden()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .cursor_pointer()
                        .hover(|d| d.opacity(0.9))
                        // PromptInput.tsx:1979.
                        .tooltip(tip(format!("Click to zoom \u{b7} [Image #{ordinal}]")))
                        .child(picture)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_lightbox(&zoom, cx);
                        })),
                )
                .child(
                    div()
                        .id(("composer-image-remove", i))
                        .debug_selector(move || format!("composer-image-remove-{i}"))
                        .absolute()
                        .top(px(-6.))
                        .right(px(-6.))
                        .rounded_full()
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel))
                        .p(px(2.))
                        .cursor_pointer()
                        .children(icon("X", 12., h(c.muted)))
                        .hover(move |d| d.text_color(red400))
                        // PromptInput.tsx:1992.
                        .tooltip(tip(format!("Remove [Image #{ordinal}]")))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.remove_image(&id, window, cx);
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(-4.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .rounded(px(4.))
                                .bg(h(c.panel))
                                .px(px(4.))
                                .font_family(fonts::MONO)
                                .text_size(px(9.))
                                .text_color(h(c.muted))
                                .child(format!("#{ordinal}")),
                        ),
                )
        });
        Some(
            div()
                .debug_selector(|| "composer-images".into())
                .mb(px(8.))
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(a(c.panel_2, 40.))
                .p(px(8.))
                .children(chips)
                .child(
                    div()
                        .debug_selector(|| "composer-images-count".into())
                        .self_center()
                        .text_size(px(10.))
                        .text_color(h(c.muted))
                        .child(format!(
                            "{n} image{} attached",
                            if n == 1 { "" } else { "s" }
                        )),
                )
                .into_any_element(),
        )
    }
}

impl ComposerView {
    /// `ImageLightbox` (ImageLightbox.tsx:33) over the window: the image
    /// at up to 92% x 86% of it, its `Image #N` label top left, the X top
    /// right; a click outside the image closes it.
    fn lightbox_view(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.lightbox.clone()?;
        let Some(im) = self.model.images().iter().find(|im| im.id == id).cloned() else {
            // The image went (removed, sent): nothing to show.
            self.lightbox = None;
            return None;
        };
        let thumb = self.thumbs.get(&id).cloned().flatten();
        let vp = window.viewport_size();
        let label = format!("Image #{}", rules::num_text(im.ordinal));
        let white80 = gpui_kit::white().opacity(0.8);
        let black = |pct: f32| gpui_kit::black().opacity(pct / 100.);
        let close = cx.listener(|this, _, _, cx| this.close_lightbox(cx));
        let close_x = cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.close_lightbox(cx);
        });
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(point(px(0.), px(0.)))
                    .child(
                        div()
                            .id("composer-lightbox")
                            .debug_selector(|| "composer-lightbox".into())
                            .occlude()
                            .w(vp.width)
                            .h(vp.height)
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(black(85.))
                            .p(px(16.))
                            .on_click(close)
                            .child(
                                div()
                                    .absolute()
                                    .left(px(16.))
                                    .top(px(16.))
                                    .rounded(px(6.))
                                    .bg(black(60.))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .font_family(fonts::MONO)
                                    .text_size(px(12.))
                                    .text_color(white80)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .id("composer-lightbox-close")
                                    .debug_selector(|| "composer-lightbox-close".into())
                                    .absolute()
                                    .right(px(16.))
                                    .top(px(16.))
                                    .rounded_full()
                                    .bg(black(60.))
                                    .p(px(6.))
                                    .cursor_pointer()
                                    .hover(|d| d.bg(black(80.)))
                                    .children(icon("X", 20., white80))
                                    .on_click(close_x),
                            )
                            .child(
                                div()
                                    .id("composer-lightbox-image")
                                    .debug_selector(|| "composer-lightbox-image".into())
                                    .rounded(px(8.))
                                    .overflow_hidden()
                                    .shadow_2xl()
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .children(thumb.map(|t| {
                                        img(t)
                                            .max_w(vp.width * 0.92)
                                            .max_h(vp.height * 0.86)
                                            .object_fit(ObjectFit::Contain)
                                    })),
                            ),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

impl gpui_kit::Focusable for ComposerView {
    fn focus_handle(&self, cx: &gpui_kit::App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}
