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
//! [`Composer::announcement`], drawn as ChatSurface's polite live region
//! ([`QUEUE_LIVE_ID`], U22g).
//!
//! Accessibility (U22g, on `claudius-a11y`): every control is a named
//! Button reached by Tab and pressed by Enter or Space, with a 2 px inset
//! focus ring; the editor is named by its placeholder, as a `<textarea>`
//! without a label is; the pickers are ListBoxes of options with their
//! selection, position and set size (the editor keeps the focus; no
//! `aria_active_descendant`, which GPUI only honours for a descendant of
//! the focused node, and the editor is the pickers' sibling); the sudo card
//! is a modal Dialog; and the notices are live Status nodes.
//!
//! Attachments (U07c) come in through the editor's paste hook
//! (`Textarea::on_paste`: a clipboard image or copied files, else the text
//! half, [`Composer::paste_text`]), a file dropped anywhere on the composer
//! (GPUI's `ExternalPaths` drop) and the paperclip (the platform's open
//! dialog, `prompt_for_paths`). The files are read off the UI thread and go
//! to [`Composer::ingest`]; the attached images show as chips over the box
//! (a thumbnail, `#N`, and an X that removes it and its tokens); a click
//! on one opens it over the window: claudius-chat's
//! [`image_lightbox`], the transcript's lightbox too (U05n: Escape, the X
//! or a click outside it closes it). Voice dictation is a seam: no mic
//! button until U07c3.
//!
//! The resize handle (U21c2l, [`crate::resize`]) is the 8 px strip over
//! the frame: a drag pins the text area's height (`userMaxPx`), a double
//! click or a drag to the bottom gives it back to its content, the arrow
//! keys move it by 24 px. The pinned height is the window's
//! `localStorage` item `claudius.prompt.maxHeight`: the host hands it in
//! ([`ComposerView::set_stored_max_height`]) and takes the writes
//! ([`ComposerEvent::Store`]).

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use claudius_a11y::{
    A11yExt as _, FocusScroll as _, Live, Message, Messages as _, Pressable as _, Ring, Role,
};
use claudius_chat::view::lightbox::{self, image_lightbox};
use claudius_client::AttachedImage;
use claudius_client::effect::{FetchOutcome, TimerId};
use claudius_dialog::FocusLoan;
use claudius_gpui_theme::motion::spinning;
use claudius_gpui_theme::picture::{CHIP, Picture, picture_format};
use claudius_gpui_theme::{ThemeName, density, fonts, hsla, icons, inner_radius};
use claudius_theme::chat::ChatSize;
use claudius_theme::prompt::{ComposerState, PromptColor, composer_frame};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use futures::channel::oneshot;
use futures::future::Shared;
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnchoredPositionMode, AnyElement, AnyView, AnyWindowHandle, App, AppContext as _, ClickEvent,
    ClipboardEntry, ClipboardItem, Context, DispatchPhase, Div, Entity, EntityInputHandler as _,
    ExternalPaths, FocusHandle, Focusable as _, FontWeight, HighlightStyle, Hsla, Image,
    InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, PathPromptOptions, Pixels, Render,
    ScrollHandle, StatefulInteractiveElement as _, StyleRefinement, Styled as _, StyledImage as _,
    StyledText, Subscription, Task, Window, WindowVisibility, anchored, canvas, deferred, div,
    point, px,
};
use serde_json::json;

use crate::dispatch::{Host, PickerClaim, SendFacts, TOAST_MS};
use crate::focus::{FocusAt, HostFocus, KeyPath, Pending, ReadyDeps, WEB_PAGE};
use crate::intake;
use crate::model::{
    AtMenuView, Composer, EmojiMenu, Incoming, Key, Menu, Out, SessionView, SlashArgMenu, SlashMenu,
};
use crate::resize;
use crate::rules::{self, HintState};
use crate::target::{ComposerTarget, SessionCall, Unsent};
use crate::wide_drop::WideDrop;

mod fake_audio;
mod live;
mod voice;
pub use fake_audio::FakeAudio;
pub use live::QUEUE_LIVE_ID;
use live::{KeepsFocus as _, sr_status};
pub use voice::{
    AudioSource, Capture, DEFAULT_LANGUAGE, MicLook, VoiceLink, VoiceStream, mic_look,
};

/// The editor's rows before its first frame; from then on
/// [`editor_rows`] of the drawn text size.
const MAX_ROWS: usize = 13;

/// `leading-[1.7]` (PromptInput.tsx:2243): the text area's line box is
/// 1.7 x its own font size, whatever the Chat size.
pub const EDITOR_LEADING: f32 = 1.7;

/// `DEFAULT_MAX_PX` (PromptInput.tsx:426): the height the text area
/// grows to before it scrolls.
pub const EDITOR_MAX_PX: f32 = 320.;

/// The text area's own padding left and right of its rows:
/// gpui-component's extra-small input (`Size::input_px`), the one size
/// with no padding above and below (`Size::input_py`). The TS
/// `<textarea>` has no padding at all, so the box is drawn this much wider
/// on each side than its slot.
pub const EDITOR_PAD_X: f32 = 4.;

/// One row of the text area at a font size: [`EDITOR_LEADING`] of it, as
/// GPUI rounds a line height, to a whole pixel (23.8 px is 24).
pub fn editor_line(font_px: f32) -> f32 {
    (font_px * EDITOR_LEADING).round()
}

/// The most rows the text area grows to by its row count at a font size:
/// the whole rows within `Math.min(el.scrollHeight, DEFAULT_MAX_PX)`
/// (PromptInput.tsx:847), and never less than one (13 rows of 24 px at the
/// default 14 px). gpui-component's auto-grow counts rows; a draft with
/// more rows than these is [`editor_capped`].
pub fn editor_rows(font_px: f32) -> usize {
    let line = editor_line(font_px);
    if line > 0. && line.is_finite() {
        ((EDITOR_MAX_PX / line).floor() as usize).max(1)
    } else {
        MAX_ROWS
    }
}

/// Whether a draft of `rows` wrapped rows is taller than
/// [`EDITOR_MAX_PX`] at a font size: the box is then that height exactly
/// and scrolls, its last row cut mid-line as the TS's `max` cuts it
/// (PromptInput.tsx:847), instead of stopping at the last whole row.
pub fn editor_capped(rows: usize, font_px: f32) -> bool {
    rows as f32 * editor_line(font_px) > EDITOR_MAX_PX
}

/// The height the text area takes for a draft of `rows` wrapped rows with
/// no pin (`autosize`, PromptInput.tsx:846-847): its rows, one at least,
/// or [`EDITOR_MAX_PX`] when they are taller than that. It is what
/// `ta.getBoundingClientRect().height` reads when a drag of the resize
/// handle starts (:860).
pub fn editor_height(rows: usize, font_px: f32) -> f32 {
    if editor_capped(rows, font_px) {
        EDITOR_MAX_PX
    } else {
        rows.max(1) as f32 * editor_line(font_px)
    }
}

/// The rows gpui-component's auto-grow may count while the text area is
/// pinned to `height` px by the resize handle (U21c2l): the whole rows
/// within it, one at least, so that the box's own least height (its rows)
/// never passes the pin and `Textarea::h` sets the height exactly.
pub fn pinned_rows(height: f64, font_px: f32) -> usize {
    let line = f64::from(editor_line(font_px));
    if line > 0. && line.is_finite() && height.is_finite() {
        ((height / line).floor() as usize).max(1)
    } else {
        1
    }
}

/// `MouseEvent.clientY`: a whole CSS pixel.
fn client_y(y: Pixels) -> f64 {
    f64::from(f32::from(y)).floor()
}

/// The resize handle's hover group (`group`, PromptInput.tsx:2051).
const RESIZE_GROUP: &str = "composer-resize";

/// A drag of the resize handle (`onResizeHandleDown`'s closure,
/// PromptInput.tsx:860-862).
#[derive(Clone, Copy, Debug, PartialEq)]
struct ResizeDrag {
    /// `startHeight`: the text area's height at the press.
    start_height: f64,
    /// `startY`.
    start_y: f64,
    /// `hardCap`, from the window's height at the press.
    cap: f64,
}

/// The text area's font size: `--chat-text`, x0.93 in bash mode
/// (PromptInput.tsx:2244-2246).
pub fn editor_font(chat_text: f32, bash: bool) -> f32 {
    if bash { chat_text * 0.93 } else { chat_text }
}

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

/// What takes the focus when Tab leaves the box, while a card of the chat
/// waits for an answer; `None` leaves Tab to the window's order. Run once the
/// composer is free.
pub type NextStop = Rc<dyn Fn(&App) -> Option<MoveFocus>>;
pub type MoveFocus = Box<dyn FnOnce(&mut Window, &mut App)>;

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
    let stack = window.context_stack();
    if stack.iter().any(|c| c.contains(WEB_PAGE)) {
        FocusAt::Page
    } else if stack.iter().any(|c| c.contains("Input")) {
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

/// `active:scale-95` on a 32 px round button: GPUI has no transforms, so the
/// disc gets smaller (30.4 px, 30 in whole pixels: it stays centred) and a
/// margin holds its place.
fn pressed(d: StyleRefinement) -> StyleRefinement {
    d.size(px(30.)).m(px(1.))
}

/// A hover tooltip: the TS's `title=`. gpui-component's `Tooltip` with the
/// text, in a view whose test selector is `tooltip: {text}` (as
/// claudius-overlays' `tooltip`), so a test can see which one a hover
/// opened.
fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| {
        let tip = Tooltip::new(text.clone()).build(window, cx);
        let text = text.clone();
        cx.new(|_| Tip { text, tip }).into()
    }
}

struct Tip {
    text: String,
    tip: AnyView,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let sel = format!("tooltip: {}", self.text);
        div().debug_selector(move || sel).child(self.tip.clone())
    }
}

/// The line beside the attached images' chips (PromptInput.tsx:2001):
/// "1 image attached", "2 images attached".
pub fn images_caption(n: usize) -> String {
    format!("{n} image{} attached", if n == 1 { "" } else { "s" })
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
                path: None,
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
            let path_str = path.to_string_lossy().into_owned();
            let is_file = std::fs::metadata(&path).map(|m| (m.is_file(), m.len()));
            match (intake::image_media_type(&name), is_file) {
                (Some(media_type), Ok((true, size))) => Incoming::Image {
                    path: Some(path_str),
                    name,
                    media_type: media_type.to_owned(),
                    size,
                    data: (size <= intake::MAX_IMAGE_BYTES)
                        .then(|| std::fs::read(&path).ok())
                        .flatten()
                        .map(|b| intake::base64_encode(&b)),
                },
                (Some(media_type), Err(_)) => Incoming::Image {
                    path: Some(path_str),
                    name,
                    media_type: media_type.to_owned(),
                    size: 0,
                    data: None,
                },
                _ => Incoming::File {
                    path: Some(path_str),
                    name,
                },
            }
        }
    }
}

/// How long the button that takes the other's place (Send, Stop) lets
/// clicks go: a double-click on Send isn't a Stop (GF558).
const END_SWAP_GUARD: Duration = Duration::from_millis(400);

/// Send's and Stop's shared spot, as last drawn (GF558).
struct EndSwap {
    /// It was Stop.
    pending: bool,
    session: Option<String>,
    /// When one took the other's place in this chat.
    at: Option<Instant>,
}

/// The composer's key context: the focus is in the box or on one of the
/// composer's controls while `window.context_stack()` holds it.
pub const KEY_CONTEXT: &str = "Composer";

/// The paperclip's `title` (PromptInput.tsx:2097): its tooltip and its name.
pub const ATTACH_TITLE: &str = "Attach file \u{2014} images embed inline, other files are \
                                inserted as @path mentions";
/// The Queue button's `title` (PromptInput.tsx:2294).
pub const QUEUE_TITLE: &str = "Queue \u{2014} sends after current response";
/// The Stop button's `title` (PromptInput.tsx:2308).
pub const INTERRUPT_TITLE: &str = "Interrupt";
/// The Send button's `title` (PromptInput.tsx:2322).
pub const SEND_TITLE: &str = "Send";
/// Its `title` while a Send waits for the dictation's last words.
pub const SEND_HELD_TITLE: &str = "Sending once dictation finishes\u{2026}";
/// "Send all now" and the footer hint's `title` (QueueIndicator.tsx:78,
/// PromptInput.tsx:2459).
pub const SEND_ALL_TITLE: &str = "Send all queued messages now (Ctrl+Enter) \u{2014} running tools move to \
                                  the background";
/// The sudo card's `aria-label` (PromptInput.tsx:2514).
pub const SUDO_LABEL: &str = "Enter sudo password";
/// The sudo field's `placeholder` (PromptInput.tsx:2551), its name.
pub const SUDO_FIELD_LABEL: &str = "Password";

/// What the composer tells its host.
#[derive(Clone, Debug, PartialEq)]
pub enum ComposerEvent {
    /// A slash command's host half (U07d).
    Host(Host),
    /// The resize handle's write to the window's `localStorage` (U21c2l):
    /// [`resize::STORAGE_KEY`] set or removed.
    Store(resize::Store),
    /// The goal editor ([`ComposerView::for_goal`]) was sent.
    Submit {
        text: String,
        images: Vec<AttachedImage>,
    },
    /// Its Stop, or Ctrl+C (`onInterrupt`).
    Interrupt,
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
    /// The session whose goal is edited here ([`Self::for_goal`]): the box
    /// follows its status and folder, and keeps no draft in it.
    goal_of: Option<String>,
    /// The calls on their way, oldest first, by token.
    outgoing: BTreeMap<u64, Shared<oneshot::Receiver<serde_json::Value>>>,
    /// The target has them now: it saves what isn't sent.
    handed_over: Rc<Cell<bool>>,
    view: SessionView,
    editor: Entity<TextareaState>,
    sudo: Entity<InputState>,
    theme: ThemeName,
    /// Settings → Chat size (`lib/client/chat-size.ts`): "auto" until the
    /// host sets it.
    chat_size: ChatSize,
    /// The font size the text area's rows were last fitted to: see
    /// [`Self::fit_editor`].
    editor_fit: Option<f32>,
    /// `userMaxPx` (U21c2l, [`crate::resize`]): the height the resize
    /// handle pinned the text area to, whatever its content.
    user_max: Option<f64>,
    /// `localStorage`'s [`resize::STORAGE_KEY`] item as the composer last
    /// knew it: the host's ([`Self::set_stored_max_height`]), then its own
    /// writes. A new mount reads it again ([`Self::remount`]).
    stored_max: Option<String>,
    /// The handle's drag in progress.
    resize_drag: Option<ResizeDrag>,
    /// The handle's own focus (`tabIndex={0}`, PromptInput.tsx:2028).
    resize_focus: FocusHandle,
    applied_rev: u64,
    placeholder: &'static str,
    disabled: bool,
    /// ChatSurface's toast (`onNotice`), until its time is up.
    toast: Option<String>,
    /// The shown toast's timer (`toastTimerRef`).
    toast_timer: Option<Task<()>>,
    /// The editor's selection when an open menu last followed it.
    menu_sel: Option<Range<usize>>,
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
    next_stop: Option<NextStop>,
    /// Tab brought the focus here past the card that waits, and nothing was
    /// typed since: the next Tab goes on in the window's order, so that it
    /// reaches every control.
    passed_card: bool,
    /// The control of a card that Tab went to from here: Shift+Tab as the
    /// next key comes back.
    card_stop: Option<FocusHandle>,
    /// The sudo card was drawn last frame (its field takes focus on mount).
    sudo_shown: bool,
    /// The sudo card's own focus: its Tab trap's container (U22g4), and
    /// where the focus goes when the card mounts with its field disabled.
    sudo_trap: FocusHandle,
    /// The open picker's scroll, and the row it last scrolled to.
    menu_scroll: ScrollHandle,
    scrolled_to: Option<(&'static str, usize)>,
    host: HostFacts,
    /// The host's half of `sendDisabled` ([`Self::set_send_paused`]).
    send_paused: bool,
    /// The chips' thumbnails, decoded once per image id (`None`: the
    /// payload doesn't decode, a placeholder shows).
    thumbs: HashMap<String, Option<Picture>>,
    /// The chip open in the lightbox (its image id).
    lightbox: Option<String>,
    /// Its picture at full size, kept while it is open.
    lightbox_picture: Option<Picture>,
    /// The lightbox's focus (a chip's click moves the window's there, as
    /// the clicked `<button>` takes it in the TS), and the window it was
    /// last drawn in (its Escape is that window's).
    lightbox_focus: FocusHandle,
    /// What had the focus before it: the message box, or the chip.
    lightbox_loan: Option<FocusLoan>,
    lightbox_window: Option<AnyWindowHandle>,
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
    /// Whether the last button drawn was Stop, and when it took Send's
    /// place or gave it back.
    end_swap: Option<EndSwap>,
    audio: Option<Arc<dyn AudioSource>>,
    /// Why this system has no dictation ([`Self::set_no_dictation`]).
    no_dictation: Option<&'static str>,
    voice_lang: String,
    /// The open event source's reader (dropping it closes the source).
    voice_stream: Option<Task<()>>,
    /// The live microphone, and the task waiting for it then reading it.
    capture: Option<Box<dyn Capture>>,
    capture_task: Option<Task<()>>,
    /// The dictation's chunks going up, until its close takes them.
    uploads: Option<voice::Uploads>,
    _subs: Vec<Subscription>,
    _listen: Task<()>,
    _watch_drafts: Task<()>,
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
            // `placeholder:text-[var(--muted)]/70` (PromptInput.tsx:2686,
            // U43a2). `onChange` runs for every `input` event, a
            // composition's included (U22g1): the editor reports each
            // preedit edit.
            TextareaState::new(window, cx)
                .auto_grow(1, MAX_ROWS)
                .submit_on_enter(true)
                .placeholder(placeholder)
                .placeholder_color(claudius_gpui_theme::placeholder_muted(70.))
                .report_preedit(true)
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
        // The textarea's `onSelect` (PromptInput.tsx:2663).
        let on_select = cx.observe_in(&editor, window, |this, _, window, cx| {
            this.on_editor_select(window, cx);
        });
        let on_sudo = cx.subscribe_in(
            &sudo,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.submit_sudo(window, cx),
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
                _ => {}
            },
        );
        let focus = editor.read(cx).focus_handle(cx);
        let weak = cx.entity().downgrade();
        let on_focus = cx.on_focus(&focus, window, |this, window, cx| {
            this.passed_card = window.pending_tab_focus() && this.waiting_card(cx).is_some();
        });
        let intercept = cx.intercept_keystrokes(move |ev, window, cx| {
            // A web page's keys are its own.
            if ev.context_stack.iter().any(|c| c.contains(WEB_PAGE)) {
                return;
            }
            let Some(view) = weak.upgrade() else { return };
            // The lightbox's window `keydown` listener (ImageLightbox.tsx:34):
            // Escape closes it, and goes no further.
            if view.read(cx).lightbox_closes_on(&ev.keystroke.key, window) {
                view.update(cx, |v, cx| v.close_lightbox(cx));
                cx.stop_propagation();
                return;
            }
            if view.read(cx).card_stop.is_some()
                && view.update(cx, |v, cx| v.back_from_card(&ev.keystroke, window, cx))
            {
                cx.stop_propagation();
                return;
            }
            let mounted = view.read(cx).mounted_in(window, cx);
            let handled = match crate::focus::key_path(focus.is_focused(window), mounted) {
                KeyPath::Box => view.update(cx, |v, cx| {
                    v.on_keystroke(&ev.keystroke, ev.is_held, window, cx)
                }),
                // What is open over the page has the keys: a menu under it
                // takes none (GF637).
                KeyPath::Picker if view.read(cx).under_overlay(window, cx) => false,
                KeyPath::Picker => view.update(cx, |v, cx| {
                    v.on_picker_keystroke(&ev.keystroke, ev.is_held, window, cx)
                }),
                KeyPath::None => false,
            };
            if handled {
                cx.stop_propagation();
            }
        });
        // PromptInput's window `focus` listener (U07f).
        let on_activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let mounted = this.goal_of.is_none() && this.mounted_in(window, cx);
                this.pending_focus.on_activation(mounted);
                cx.notify();
            }
        });
        // `useVoice`'s `visibilitychange` listener (CC 2.1.332), in whichever
        // window the box is: the main one, a split pane or a pop-out.
        let on_visibility = cx.observe_window_visibility(window, |this, v, window, cx| {
            this.on_window_visibility(v, window, cx);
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
                        .or(this.goal_of.as_deref())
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
        // The footer's "Draft not saved" comes and goes (GF969).
        let mut drafts = target.draft_changes();
        let watch_drafts = cx.spawn_in(window, async move |this, cx| {
            while drafts.next().await.is_some() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        let mut model = Composer::new();
        let hidden = window.visibility() == WindowVisibility::Hidden;
        // Nothing is dictated yet: no outs.
        model.voice_visibility_changed(hidden);
        ComposerView {
            target,
            model,
            goal_of: None,
            outgoing: BTreeMap::new(),
            handed_over: Rc::default(),
            view: SessionView::default(),
            editor,
            sudo,
            theme,
            chat_size: ChatSize::default(),
            editor_fit: None,
            user_max: None,
            stored_max: None,
            resize_drag: None,
            resize_focus: cx.focus_handle().tab_stop(true),
            applied_rev: 0,
            placeholder,
            disabled: false,
            toast: None,
            toast_timer: None,
            menu_sel: None,
            started: cx.background_executor().now(),
            timers: HashMap::new(),
            focus_deps: ReadyDeps::default(),
            pending_focus: Pending::default(),
            focus_probe: None,
            next_stop: None,
            passed_card: false,
            card_stop: None,
            sudo_shown: false,
            sudo_trap: cx.focus_handle(),
            menu_scroll: ScrollHandle::new(),
            scrolled_to: None,
            host: HostFacts::default(),
            send_paused: false,
            thumbs: HashMap::new(),
            lightbox: None,
            lightbox_picture: None,
            lightbox_focus: cx.focus_handle(),
            lightbox_loan: None,
            lightbox_window: None,
            page: None,
            wide_drop_target: false,
            wide_drop: WideDrop::default(),
            voice_link: None,
            end_swap: None,
            audio: None,
            no_dictation: None,
            voice_lang: crate::voice::language_of(DEFAULT_LANGUAGE),
            voice_stream: None,
            capture: None,
            capture_task: None,
            uploads: None,
            _subs: vec![
                on_edit,
                on_select,
                on_sudo,
                on_focus,
                intercept,
                on_activation,
                on_visibility,
                on_release,
                on_quit,
            ],
            _listen: listen,
            _watch_drafts: watch_drafts,
        }
    }

    /// The goal editor (`GoalBanner`'s `PromptInput`): a box for `session`'s
    /// goal, holding `text`. It takes pictures and `@` files, runs no
    /// command, and hands what is sent to its host
    /// ([`ComposerEvent::Submit`]).
    pub fn for_goal(
        target: Arc<dyn ComposerTarget>,
        session: &str,
        text: &str,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(target, theme, window, cx);
        this.model = Composer::plain();
        this.goal_of = Some(session.to_owned());
        this.reread(window, cx);
        this.inject(text, window, cx);
        this
    }

    /// A selector of this box: the goal editor's are its own
    /// (`testIdPrefix="goal-prompt"`).
    fn sel(&self, name: &'static str) -> String {
        match &self.goal_of {
            Some(_) => name.replacen("composer", "goal-prompt", 1),
            None => name.to_owned(),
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

    /// The sudo password field's current border colour: `--accent` when the
    /// field is focused and enabled (`focus:border-[var(--accent)]`,
    /// PromptInput.tsx:2554), else `--border`.
    pub fn sudo_input_border(&self, window: &Window, cx: &App) -> Hsla {
        let c = self.colors();
        let focused =
            !self.model.bash_running() && self.sudo.read(cx).focus_handle(cx).is_focused(window);
        sudo_input_border_color(&c, focused)
    }

    /// The sudo card's own focus: its Tab trap's container (U22g4).
    pub fn sudo_focus(&self) -> &FocusHandle {
        &self.sudo_trap
    }

    pub fn toast(&self) -> Option<&str> {
        self.toast.as_deref()
    }

    /// `flushPendingDraft(ref, { unloading: true })`: fire and forget.
    fn flush_on_exit(&mut self) {
        for out in self.model.unmount(true) {
            match out {
                Out::Fetch(req) => drop(self.target.fetch(req)),
                Out::SaveToDraft {
                    session,
                    text,
                    images,
                } => {
                    self.target.save_to_draft(&session, &text, &images);
                }
                _ => {}
            }
        }
        // The messages without an answer yet: no task of the view's runs any
        // more on a quit (GF724).
        let model = &self.model;
        let sent: Vec<Unsent> = std::mem::take(&mut self.outgoing)
            .into_iter()
            .filter_map(|(token, answer)| {
                let (session, what) = model.outgoing(token)?;
                Some(Unsent {
                    session,
                    what,
                    answer,
                })
            })
            .collect();
        if !sent.is_empty() && self.target.keep_unsent(sent) {
            self.handed_over.set(true);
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
        if let Some(id) = id {
            claudius_core::last_chat::used(id);
        }
        let outs = self.model.bind(id);
        self.clear_password(window, cx);
        self.reread(window, cx);
        self.run(outs, window, cx);
        // Off the chat page the shell binds none: the composer unmounts.
        if id.is_none() {
            self.pending_focus.cancel();
        }
        self.follow_ready(window, cx);
    }

    /// What is typed in the password card goes with the card.
    fn clear_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sudo.update(cx, |s, cx| s.set_value("", window, cx));
    }

    /// Lets the session go before another box takes it: what is typed goes to
    /// its draft now. The next [`Self::set_session`] binds as usual.
    pub fn leave_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let outs = self.model.bind(None);
        self.clear_password(window, cx);
        self.reread(window, cx);
        self.run(outs, window, cx);
        self.follow_ready(window, cx);
    }

    /// The page asks for the caret (`focusPane`): the box takes the focus on
    /// the next frame.
    pub fn focus_box(&mut self, cx: &mut Context<Self>) {
        self.pending_focus.on_action();
        cx.notify();
    }

    /// The chat page the composer is drawn on (U07n): the workspace whose
    /// chat route shows it, `None` on any other route. ChatSurface is the
    /// page of `app/[workspaceId]/page.tsx`, so leaving it for another
    /// route unmounts PromptInput, and coming back mounts a new one;
    /// another workspace is a new document (the switcher sets
    /// `window.location.href`, useWorkspaces.ts:166-179; Next 16 alone
    /// would keep the page, its state key leaving out the segment's value,
    /// create-segment-key.js:24-29). A change away from a page is
    /// [`Self::remount`]. The host calls it before [`Self::set_session`].
    pub fn set_page(&mut self, page: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.as_deref() == page {
            return;
        }
        self.leave_page(window, cx);
        self.page = page.map(str::to_owned);
    }

    /// The page went away under the composer while the route may stay
    /// (U07o): a document load (`location.assign`; React runs no unmount
    /// cleanups, `pagehide` flushes the pending draft, PromptInput.tsx:789)
    /// or a push through `RootPage` (`/rewind`, `/resume <id>`, the
    /// cleared-from banner's Rewind: the chat page unmounts while `/`
    /// renders, then `RootRedirect` mounts it again). Either way the page
    /// that follows mounts a new PromptInput: [`Self::remount`] if the
    /// composer was on a page (off any page it already is a new mount), and
    /// no page until the host's next [`Self::set_page`]. The draft goes out
    /// once either way: the remount's flush is `pagehide`'s but for
    /// `keepalive`, which a native fetch has no use for.
    pub fn leave_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.take().is_some() {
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
        // A new PromptInput reads `localStorage` again
        // (PromptInput.tsx:444); a drag in progress was the old one's.
        self.resize_drag = None;
        self.pin(resize::read(self.stored_max.as_deref()), cx);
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

    /// Where Tab goes from the box while a card waits (GF1127).
    pub fn set_next_stop(&mut self, next: NextStop) {
        self.next_stop = Some(next);
    }

    /// Shift+Tab right after Tab went to a card: back to the box. Once the
    /// focus went on from there, Shift+Tab follows the window's order.
    /// Whether it did.
    fn back_from_card(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let there = (self.card_stop.take()).is_some_and(|at| at.is_focused(window));
        let back = there && key.key == "tab" && key.modifiers == gpui_kit::Modifiers::shift();
        if back {
            window.focus(&self.focus_handle(cx), cx);
        }
        back
    }

    fn waiting_card(&self, cx: &App) -> Option<MoveFocus> {
        self.next_stop.as_ref()?(cx)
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

    pub fn chat_size(&self) -> ChatSize {
        self.chat_size
    }

    /// Settings → Chat size: the inline `--chat-col` / `--chat-text` on
    /// `<html>` (chat-size.ts:117-123). The composer reads both, as the
    /// transcript does: its column (`max-w-[var(--chat-col)]`,
    /// PromptInput.tsx:1971), its text (`--chat-text`, x0.93 in bash mode,
    /// :2244-2246), its hint row (x0.79, :2371) and the suggestions
    /// (PromptSuggestions.tsx:21-22).
    pub fn set_chat_size(&mut self, size: ChatSize, cx: &mut Context<Self>) {
        if self.chat_size != size {
            self.chat_size = size;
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

    /// [`Self::inject`] as a recalled prompt (`draftInjection`'s
    /// `recalled: true, keepDraft: true`, PromptInput.tsx:597, CC 2.1.334):
    /// a refusal's "Edit & retry" keeps any existing non-empty draft and
    /// appends the recalled prompt below it, with its pictures.
    pub fn inject_recalled(
        &mut self,
        text: &str,
        images: Vec<AttachedImage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let outs = self.model.inject_keep_draft(text, images, true);
        self.run(outs, window, cx);
    }

    /// Appends `text` to the draft (`draftInjection`'s append mode,
    /// PromptInput.tsx:572): joins with a `\n` unless the draft is empty or
    /// already ends with one, leaving attached images untouched.
    pub fn append(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let outs = self.model.append(text);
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

    /// ChatSurface's `showToast(text)`.
    pub fn show_toast(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_toast_for(text, TOAST_MS, cx);
    }

    /// `showToast(text, ms)`: a newer toast takes over the timer.
    pub fn show_toast_for(&mut self, text: impl Into<String>, ms: f64, cx: &mut Context<Self>) {
        self.toast = Some(text.into());
        self.toast_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs_f64(ms / 1000.))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.toast = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// `handleSend(text)` from the page (the status line's Compact,
    /// [`Composer::send_from_page`]).
    pub fn send_from_page(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_facts();
        self.act(window, cx, |m| m.send_from_page(text));
    }

    /// [`Composer::send_prompt`] on `session`; `false` (and nothing sent)
    /// when the box is on another one.
    pub fn send_prompt(
        &mut self,
        session: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.model.session_id() != Some(session) {
            return false;
        }
        self.refresh_facts();
        self.act(window, cx, |m| m.send_prompt(text));
        true
    }

    /// Whether Send became Stop, or Stop Send, a moment ago: a mouse click
    /// then was meant for the other one (GF558). A key goes to what the
    /// focus is on.
    fn end_just_swapped(&self, ev: &ClickEvent, cx: &App) -> bool {
        let swapped = self.end_swap.as_ref().and_then(|s| s.at);
        let key = matches!(ev, ClickEvent::Keyboard(_));
        !key && swapped
            .is_some_and(|at| cx.background_executor().now().duration_since(at) < END_SWAP_GUARD)
    }

    /// The Stop button.
    pub fn interrupt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let outs = self.model.interrupt();
        self.run(outs, window, cx);
    }

    // ------------------------------------------------ the resize handle

    /// The window's `localStorage` item [`resize::STORAGE_KEY`], from the
    /// host: read as PromptInput's mount reads it (`useState`'s lazy
    /// init, PromptInput.tsx:444-456). The composer's own writes leave as
    /// [`ComposerEvent::Store`].
    pub fn set_stored_max_height(&mut self, raw: Option<&str>, cx: &mut Context<Self>) {
        self.stored_max = raw.map(str::to_owned);
        self.pin(resize::read(raw), cx);
    }

    /// `userMaxPx`: the height the handle pinned the text area to.
    pub fn user_max_px(&self) -> Option<f64> {
        self.user_max
    }

    /// Whether the handle is being dragged.
    pub fn resizing(&self) -> bool {
        self.resize_drag.is_some()
    }

    /// The handle's focus (Tab reaches it; a press on it does not).
    pub fn resize_focus(&self) -> &FocusHandle {
        &self.resize_focus
    }

    /// `setUserMaxPx`, and the effect that re-pins the text area
    /// (PromptInput.tsx:464-474): its rows are counted against the new
    /// height at once.
    fn pin(&mut self, px: Option<f64>, cx: &mut Context<Self>) {
        if self.user_max == px {
            return;
        }
        self.user_max = px;
        if let Some(font) = self.editor_fit {
            let rows = self.grow_rows(font);
            self.editor.update(cx, |e, cx| e.set_auto_grow(1, rows, cx));
        }
        cx.notify();
    }

    /// The most rows the text area counts for itself at a font size: the
    /// rows within the pin, else [`editor_rows`].
    fn grow_rows(&self, font: f32) -> usize {
        match self.user_max {
            Some(height) => pinned_rows(height, font),
            None => editor_rows(font),
        }
    }

    /// A `localStorage` write: remembered for the next mount, and handed
    /// to the host.
    fn store(&mut self, write: resize::Store, cx: &mut Context<Self>) {
        self.stored_max = match &write {
            resize::Store::Set(value) => Some(value.clone()),
            resize::Store::Remove => None,
        };
        cx.emit(ComposerEvent::Store(write));
    }

    /// `ta.getBoundingClientRect().height`: the pin, else what the draft's
    /// rows take ([`editor_height`]).
    fn text_area_height(&self, cx: &App) -> f64 {
        if let Some(height) = self.user_max {
            return height;
        }
        let rows = self.editor.read(cx).display_map().wrap_row_count();
        let font = self.editor_fit.unwrap_or(14.);
        f64::from(editor_height(rows, font))
    }

    /// `hardCap` (PromptInput.tsx:862) for this window.
    fn resize_cap(window: &Window) -> f64 {
        resize::hard_cap(f64::from(f32::from(window.viewport_size().height)))
    }

    /// `onResizeHandleDown` (PromptInput.tsx:857-862). Its
    /// `preventDefault` keeps the focus where it is.
    fn resize_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        self.resize_drag = Some(ResizeDrag {
            start_height: self.text_area_height(cx),
            start_y: client_y(ev.position.y),
            cap: Self::resize_cap(window),
        });
        cx.notify();
    }

    /// `onMove` (PromptInput.tsx:863-869): the height follows the pointer.
    fn resize_moved(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(d) = self.resize_drag else {
            return;
        };
        let next = resize::dragged(d.start_height, d.start_y, client_y(y), d.cap);
        self.pin(Some(next), cx);
    }

    /// `onUp` (PromptInput.tsx:870-894): the height is pinned and stored,
    /// or, at the reset threshold or under it, given back to the content.
    fn resize_released(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(d) = self.resize_drag.take() else {
            return;
        };
        let last = resize::dragged(d.start_height, d.start_y, client_y(y), d.cap);
        match resize::released(last) {
            Some(height) => {
                self.pin(Some(height), cx);
                self.store(resize::Store::Set(resize::stored(height)), cx);
            }
            None => self.reset_max_height(cx),
        }
        cx.notify();
    }

    /// `onResizeHandleDoubleClick` (PromptInput.tsx:899-907): the pin and
    /// its stored value go, and the text area follows its content again.
    pub fn reset_max_height(&mut self, cx: &mut Context<Self>) {
        self.resize_drag = None;
        self.pin(None, cx);
        self.store(resize::Store::Remove, cx);
        cx.notify();
    }

    /// Arrow Up (`up`) or Down on the focused handle
    /// (PromptInput.tsx:2031-2046): the height moves by 24 px and is
    /// stored.
    pub fn nudge_max_height(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.text_area_height(cx);
        let next = resize::nudged(current, up, Self::resize_cap(window));
        self.pin(Some(next), cx);
        self.store(resize::Store::Set(resize::stored(next)), cx);
    }

    /// The handle over the frame (PromptInput.tsx:2021-2054): a
    /// `role="separator"` strip 8 px tall with a 48 px bar, a Tab stop,
    /// its `title` as tooltip. The bar lights under the pointer and under
    /// the keyboard focus (`group-hover`, `group-focus-visible`: a press
    /// never focuses the handle, so its focus is the keyboard's).
    fn resize_handle(&self, c: &Colors, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let inner = f64::from(f32::from(window.viewport_size().height));
        let lit = a(c.accent, 60.);
        let bar = if self.resize_focus.is_focused(window) {
            lit
        } else {
            h(c.border)
        };
        let ring = Ring::from(c.accent);
        div()
            .id(resize::HANDLE_ID)
            .debug_selector(|| resize::HANDLE_ID.into())
            .track_focus(&self.resize_focus)
            .role(Role::Splitter)
            .aria_label(resize::HANDLE_LABEL)
            .aria_orientation(gpui_kit::accesskit::Orientation::Horizontal)
            .aria_min_numeric_value(resize::MIN_MAX_PX)
            .aria_max_numeric_value(resize::aria_max(inner))
            .aria_numeric_value(resize::aria_now(self.user_max))
            .group(RESIZE_GROUP)
            .w_full()
            .h(px(resize::HANDLE_PX))
            .cursor_ns_resize()
            // The handle has no `focus:outline-none`: Chromium's own focus
            // outline, which the toolkit's ring stands in for.
            .focus_visible(move |s| ring.style(s))
            .tooltip(tip(resize::HANDLE_TITLE.into()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.resize_down(ev, window, cx);
                }),
            )
            // `onDoubleClick`: the second release over the handle.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    if ev.click_count == 2 {
                        this.reset_max_height(cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let up = match ev.keystroke.key.as_str() {
                    "up" => true,
                    "down" => false,
                    _ => return,
                };
                // Not stopped: the TS's `e.preventDefault()` (:2034) keeps
                // the page from scrolling, and the key still reaches the
                // window's `keydown` listeners (an open question card's
                // Up / Down, AskUserQuestionPrompt.tsx:285-293).
                this.nudge_max_height(up, window, cx);
            }))
            .child(
                div()
                    .debug_selector(|| "composer-resize-bar".into())
                    .mx_auto()
                    .h(px(resize::HANDLE_BAR_H))
                    .w(px(resize::HANDLE_BAR_W))
                    .rounded_full()
                    .bg(bar)
                    .group_hover(RESIZE_GROUP, move |s| s.bg(lit)),
            )
            .a11y()
            .into_any_element()
    }

    /// The drag's `window` listeners (`mousemove`, `mouseup`,
    /// PromptInput.tsx:895-896), there while a drag is on: the pointer is
    /// followed anywhere in the window. A move with the button no longer
    /// down ends the drag there (a release the window never saw).
    fn resize_listeners(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.resize_drag?;
        let on_move = cx.entity().downgrade();
        let on_up = on_move.clone();
        Some(
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        on_move
                            .update(cx, |this, cx| {
                                if ev.pressed_button == Some(MouseButton::Left) {
                                    this.resize_moved(ev.position.y, cx);
                                } else {
                                    this.resize_released(ev.position.y, cx);
                                }
                            })
                            .ok();
                    });
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                            on_up
                                .update(cx, |this, cx| this.resize_released(ev.position.y, cx))
                                .ok();
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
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
        let session = self.model.session_id().map(str::to_owned);
        self.attach_to(session, files, window, cx);
    }

    /// Whether files chosen in `session`'s box are this box's: not once the
    /// pane shows another chat (GF202). A new chat gets its session while
    /// its files are read.
    fn takes_files_of(&mut self, session: &Option<String>, cx: &mut Context<Self>) -> bool {
        let ours = session.is_none() || session.as_deref() == self.model.session_id();
        if !ours {
            self.show_toast("The files weren't attached: this is another chat now.", cx);
        }
        ours
    }

    fn attach_to(
        &mut self,
        session: Option<String>,
        files: Vec<Attach>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if files.is_empty() || !self.takes_files_of(&session, cx) {
            return;
        }
        let read =
            cx.background_spawn(
                async move { files.into_iter().map(read_attach).collect::<Vec<_>>() },
            );
        cx.spawn_in(window, async move |this, cx| {
            let incoming = read.await;
            this.update_in(cx, |this, window, cx| {
                if this.takes_files_of(&session, cx) {
                    this.ingest(incoming, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Attaches files already read (a host that read them itself).
    pub fn ingest(&mut self, incoming: Vec<Incoming>, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.model.images().len();
        let bash = self.model.is_bash_mode();
        let text = self.model.value().to_owned();
        let caret = self.editor.read(cx).cursor();
        let outs = self
            .model
            .ingest(incoming, caret, &mut claudius_client::env::SystemEnv);
        self.run(outs, window, cx);
        // The `!` branch's and the image branch's `el.focus()`.
        if self.model.images().len() > before || (bash && self.model.value() != text) {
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
        // The dialog doesn't block the window.
        let session = self.model.session_id().map(str::to_owned);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update_in(cx, |this, window, cx| {
                    let files = paths.into_iter().map(Attach::Path).collect();
                    this.attach_to(session, files, window, cx);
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
            if let Some(loan) = self.lightbox_loan.take() {
                loan.give_back_later(cx);
            }
            cx.notify();
        }
    }

    /// The image id the lightbox shows.
    pub fn lightbox(&self) -> Option<&str> {
        self.lightbox.as_deref()
    }

    /// The lightbox's focus (a chip's click moves the window's there).
    pub fn lightbox_focus(&self) -> &FocusHandle {
        &self.lightbox_focus
    }

    /// Whether `key` pressed in `window` closes the open lightbox
    /// ([`lightbox::closes_on`]).
    fn lightbox_closes_on(&self, key: &str, window: &Window) -> bool {
        self.lightbox.is_some()
            && lightbox::closes_on(key, self.lightbox_window, window.window_handle())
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
        if let Some(id) = &self.goal_of {
            self.target.read(id, &mut |s| {
                view.ready = s.ready;
                view.pending = s.pending;
                view.cwd = s.cwd.as_str().map(str::to_owned);
            });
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

    /// Whether the host has something modal open over the composer.
    fn under_overlay(&self, window: &Window, cx: &App) -> bool {
        self.focus_probe
            .as_ref()
            .is_some_and(|p| p(window, cx).overlay_open)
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
    fn key_of(ks: &Keystroke, repeat: bool) -> Option<Key> {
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
            repeat,
        })
    }

    /// A key while the focus is elsewhere in the composer's window (U07h):
    /// the open picker's window listener ([`Composer::picker_key`]).
    /// `true` when it took the key.
    fn on_picker_keystroke(
        &mut self,
        ks: &Keystroke,
        repeat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(k) = Self::key_of(ks, repeat) else {
            return false;
        };
        let sel = self.editor.update(cx, |s, _| s.selected_range());
        let sel = crate::model::Selection {
            start: sel.start,
            end: sel.end,
        };
        if k.key == "Enter" {
            self.refresh_facts();
        }
        let Some(outcome) = self.model.picker_key(&k, sel) else {
            return false;
        };
        self.run(outcome.out, window, cx);
        outcome.handled
    }

    fn on_keystroke(
        &mut self,
        ks: &Keystroke,
        repeat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(k) = Self::key_of(ks, repeat) else {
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
        let selected = sel.start != sel.end;
        let recalls = rules::is_history_recall_key(key, k.meta, k.ctrl, k.shift, selected);
        let with_sent = recalls.then(|| {
            let mut view = self.view.clone();
            if let Some(id) = self.model.session_id() {
                let read = &mut |s: &_| view.sent = SessionView::sent_of(s);
                self.target.read(id, read);
            }
            view
        });
        let view = with_sent.as_ref().unwrap_or(&self.view);
        let outcome = self.model.key(&k, sel, view, now, composing);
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
            let card = (forward && !self.passed_card).then(|| self.waiting_card(cx));
            if let Some(go) = card.flatten() {
                let this = cx.weak_entity();
                window.defer(cx, move |window, cx| {
                    go(window, cx);
                    let at = window.focused(cx);
                    this.update(cx, |this, _| this.card_stop = at).ok();
                });
            } else if forward {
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

    /// `onChange` (PromptInput.tsx:2539), for every edit the editor reports,
    /// each edit of an IME preedit included.
    fn on_editor_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.editor.read(cx);
        // `composingRef`: set from `compositionstart` to `compositionend`,
        // and Chromium fires the `input` of a commit or a cancel before its
        // `compositionend`, so the edit that ends a composition still counts
        // as composing.
        let composing = s.change_is_composing();
        // `e.target.selectionStart`: in a preedit, the input method's own
        // selection, whose start may sit before the preedit's end.
        let caret = if composing {
            s.selected_range().start
        } else {
            s.cursor()
        };
        let value = s.value();
        // React fires `onChange` only for a value other than the one it last
        // saw: a commit of the preedit as it stands, the usual commit, fires
        // none (its `input` event does).
        if composing && value.as_ref() == self.model.value() {
            return;
        }
        self.passed_card = false;
        let outs = self.model.edited(&value, caret, composing);
        self.run(outs, window, cx);
    }

    /// The editor's selection may have moved: an open menu follows it.
    fn on_editor_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = self.model.picker();
        if picker.at_query.is_none() && !picker.open {
            self.menu_sel = None;
            return;
        }
        let (sel, composing) = self.editor.update(cx, |s, cx| {
            (
                s.selected_range(),
                s.marked_text_range(window, cx).is_some(),
            )
        });
        // An edit's own `Change`, and the model's own writes, come first.
        if composing
            || self.model.text_rev() != self.applied_rev
            || self.editor.read(cx).value().as_ref() != self.model.value()
            || self.menu_sel.as_ref() == Some(&sel)
        {
            return;
        }
        self.menu_sel = Some(sel.clone());
        let outs = self.model.selection_moved(crate::model::Selection {
            start: sel.start,
            end: sel.end,
        });
        self.run(outs, window, cx);
    }

    fn submit_sudo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.sudo.read(cx).value().to_string();
        // Drop it from the field at once; only the request carries it.
        self.sudo.update(cx, |s, cx| s.set_value("", window, cx));
        let outs = self.model.sudo_submit(&password);
        self.run(outs, window, cx);
    }

    fn cancel_sudo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model.sudo_cancel();
        self.sudo.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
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
        // `spellCheck={spellcheckEnabled}` (PromptInput.tsx:2531): off, the
        // underlines go at once.
        let spellcheck = self.model.spellcheck_enabled();
        self.editor
            .update(cx, |s, cx| s.set_spellcheck(spellcheck, cx));
        let placeholder = match &self.goal_of {
            Some(_) => rules::GOAL_PLACEHOLDER,
            None => rules::placeholder(self.view.ready, self.view.pending),
        };
        if placeholder != self.placeholder {
            self.placeholder = placeholder;
            self.editor
                .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        }
    }

    /// Reports a call's result to the model (after `goal`'s, for a goal's
    /// opening message). With the composer gone by then, a prompt that
    /// wasn't sent goes to its session's draft from here.
    fn wait_for_call(
        &mut self,
        token: u64,
        goal: Option<oneshot::Receiver<serde_json::Value>>,
        rx: oneshot::Receiver<serde_json::Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = self.model.outgoing(token);
        let target = self.target.clone();
        let rx = rx.shared();
        self.outgoing.insert(token, rx.clone());
        let handed_over = self.handed_over.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Some(goal) = goal {
                let v = goal.await.ok();
                this.update_in(cx, |this, window, cx| {
                    let more = this.model.goal_settled(token, v);
                    this.run(more, window, cx);
                })
                .ok();
            }
            let v = rx.await.ok();
            // The target saw it too: saved once.
            if handed_over.get() {
                return;
            }
            let answer = v.clone();
            let told = this.update_in(cx, |this, window, cx| {
                this.outgoing.remove(&token);
                let more = this.model.call_resolved(token, v, epoch_ms());
                this.run(more, window, cx);
            });
            if told.is_err()
                && let Some((session, what)) = what
                && let Some((text, images)) = what.to_save(answer.as_ref())
            {
                target.save_to_draft(&session, &text, &images);
            }
        })
        .detach();
    }

    /// [`Out::SaveToDraft`]: the target does it, or the composer's own two
    /// requests (PromptInput.tsx:1178).
    fn save_to_draft(
        &mut self,
        session: String,
        text: String,
        images: Vec<AttachedImage>,
        cx: &mut Context<Self>,
    ) {
        if self.target.save_to_draft(&session, &text, &images) {
            return;
        }
        let target = self.target.clone();
        let read = target.fetch(rules::draft_request(&session, None));
        cx.background_spawn(async move {
            let read = read
                .await
                .unwrap_or_else(|_| FetchOutcome::Failed("aborted".into()));
            let body = rules::undelivered_draft_body(&read, &text, &images);
            let _ = target
                .fetch(rules::draft_request(&session, Some(body)))
                .await;
        })
        .detach();
    }

    /// Runs what the model asked for.
    fn run(&mut self, outs: Vec<Out>, window: &mut Window, cx: &mut Context<Self>) {
        for out in outs {
            match out {
                Out::Call {
                    call: SessionCall::Interrupt,
                    ..
                } if self.goal_of.is_some() => cx.emit(ComposerEvent::Interrupt),
                Out::Submit { text, images } => cx.emit(ComposerEvent::Submit { text, images }),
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
                    let Some(t) = token else {
                        drop(self.target.call(&id, call));
                        continue;
                    };
                    if let SessionCall::SetGoal { text } = &call
                        && let Some((send, anyway)) = self.model.goal_opening(t)
                        && let Some((goal, sent)) =
                            self.target.start_goal(&id, text.clone(), send, anyway)
                    {
                        self.wait_for_call(t, Some(goal), sent, window, cx);
                        continue;
                    }
                    let rx = self.target.call(&id, call);
                    self.wait_for_call(t, None, rx, window, cx);
                }
                Out::SaveToDraft {
                    session,
                    text,
                    images,
                } => self.save_to_draft(session, text, images, cx),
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
                Out::Notice(msg) => self.show_toast(msg, cx),
                Out::NoticeFor(msg, ms) => self.show_toast_for(msg, ms, cx),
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
                .hover(|d| d.border_color(a(c.accent, 60.)).bg(h(c.panel)))
                .child(s.clone())
                // PromptSuggestions.tsx:29: a `<button>` named by its text.
                .pressable(Role::Button, s.clone(), c.accent)
                .keeps_focus()
                .on_click(cx.listener(move |this, _, window, cx| {
                    let pick = pick.clone();
                    this.refresh_facts();
                    this.act(window, cx, |m| m.pick_suggestion(&pick));
                }))
                .a11y()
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
        id: &'static str,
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
                d.hover(|d| d.bg(h(c.panel_2)).text_color(h(c.foreground)))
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
        let held = queue.iter().any(|q| q.held_by_stop);
        let header_text = if held {
            rules::QUEUE_HELD_HEADER
        } else {
            rules::QUEUE_HEADER
        };
        let header = (!queue.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(10.))
                .text_color(h(c.muted))
                .children(icon("Hourglass", 12., h(c.muted)))
                .child(
                    div()
                        .when(held, |d| d.debug_selector(|| "queue-held".into()))
                        .child(header_text.to_uppercase()),
                )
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
                            .hover(|d| d.text_color(h(c.foreground)))
                            .children(icon("Send", 12., h(c.muted)))
                            .child(rules::SEND_ALL_NOW)
                            // QueueIndicator.tsx:74-82; its `title` (:78)
                            // is the hover tooltip too (U21fx1).
                            .tooltip(tip(SEND_ALL_TITLE.into()))
                            .pressable(Role::Button, rules::SEND_ALL_NOW, c.accent)
                            .keeps_focus()
                            .aria_description(SEND_ALL_TITLE)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.act(window, cx, Composer::queue_send_all);
                            }))
                            .a11y(),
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
                // By message: its buttons' focus moves with it (GF563).
                .id(gpui_kit::SharedString::from(format!("queue-item-{}", q.id)))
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
                        .id("queue-text")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(h(c.muted))
                        .hover(|d| d.text_color(h(c.foreground)))
                        .cursor_text()
                        .child(q.text.clone())
                        // QueueIndicator.tsx:93-100: named by the message.
                        .tooltip(tip(rules::QUEUE_TEXT_TITLE.into()))
                        .pressable(Role::Button, q.text.clone(), c.accent)
                        .keeps_focus()
                        .aria_description(rules::QUEUE_TEXT_TITLE)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let id = e1.clone();
                            this.act(window, cx, |m| m.queue_edit(&id));
                        }))
                        .a11y(),
                )
                .child(
                    self.queue_button("queue-up", "ArrowUp", "Up", i > 0, c)
                        .debug_selector(move || format!("queue-up-{i}"))
                        // QueueIndicator.tsx:103-111 (`disabled={i === 0}`;
                        // a disabled button still shows its `title`).
                        .tooltip(tip(rules::QUEUE_UP_TITLE.into()))
                        .aria_description(rules::QUEUE_UP_TITLE)
                        .keeps_focus()
                        .clickable_or_disabled(
                            i == 0,
                            Role::Button,
                            "Up",
                            c.accent,
                            cx.listener(move |this, _, window, cx| {
                                let id = up.clone();
                                this.act(window, cx, |m| m.queue_move(&id, -1.0));
                            }),
                        ),
                )
                .child(
                    self.queue_button("queue-down", "ArrowDown", "Down", i + 1 < n, c)
                        .debug_selector(move || format!("queue-down-{i}"))
                        // QueueIndicator.tsx:112-120.
                        .tooltip(tip(rules::QUEUE_DOWN_TITLE.into()))
                        .aria_description(rules::QUEUE_DOWN_TITLE)
                        .keeps_focus()
                        .clickable_or_disabled(
                            i + 1 >= n,
                            Role::Button,
                            "Down",
                            c.accent,
                            cx.listener(move |this, _, window, cx| {
                                let id = down.clone();
                                this.act(window, cx, |m| m.queue_move(&id, 1.0));
                            }),
                        ),
                )
                .child(
                    self.queue_button("queue-now", "Send", "Send now", true, c)
                        .debug_selector(move || format!("queue-send-now-{i}"))
                        // QueueIndicator.tsx:124-131.
                        .tooltip(tip(rules::QUEUE_SEND_NOW_TITLE.into()))
                        .pressable(Role::Button, "Send now", c.accent)
                        .keeps_focus()
                        .aria_description(rules::QUEUE_SEND_NOW_TITLE)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let id = now.clone();
                            this.act(window, cx, |m| m.queue_send_now(&id));
                        }))
                        .a11y(),
                )
                .child(
                    self.queue_button("queue-edit", "Pencil", "Edit", true, c)
                        .debug_selector(move || format!("queue-edit-{i}"))
                        // QueueIndicator.tsx:134-142.
                        .tooltip(tip(rules::QUEUE_EDIT_TITLE.into()))
                        .pressable(Role::Button, "Edit", c.accent)
                        .keeps_focus()
                        .aria_description(rules::QUEUE_EDIT_TITLE)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let id = e2.clone();
                            this.act(window, cx, |m| m.queue_edit(&id));
                        }))
                        .a11y(),
                )
                .child(
                    self.queue_button("queue-remove", "X", "Remove", true, c)
                        .debug_selector(move || format!("queue-remove-{i}"))
                        // QueueIndicator.tsx:144-151.
                        .tooltip(tip(rules::QUEUE_REMOVE_TITLE.into()))
                        .pressable(Role::Button, "Remove", c.accent)
                        .keeps_focus()
                        .aria_description(rules::QUEUE_REMOVE_TITLE)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let id = rm.clone();
                            this.act(window, cx, |m| m.queue_remove(&id));
                        }))
                        .a11y(),
                )
        });
        let amber = step("amber-500");
        let sdk_row = (sdk > 0.0).then(|| {
            div()
                .id("sdk-queued-turns")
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
                // QueueIndicator.tsx:158.
                .tooltip(tip(rules::SDK_QUEUED_TURNS_TITLE.into()))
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
        let left: AnyElement = if self.model.voice_send_held() {
            self.voice_send_held_notice(text)
        } else if let Some(n) = self.model.send_failed_notice() {
            // `role="status"` (PromptInput.tsx:2375).
            div()
                .id("composer-send-failed-notice")
                .a11y_message(Message::Status, Live::Polite, n.to_owned())
                .debug_selector(|| "composer-send-failed-notice".into())
                .text_color(amber)
                .child(n.to_owned())
                .into_any_element()
        } else if self
            .model
            .session_id()
            .is_some_and(|s| self.target.draft_unsaved(s))
        {
            div()
                .id("composer-draft-not-saved")
                .a11y_message(Message::Status, Live::Polite, rules::DRAFT_NOT_SAVED)
                .debug_selector(|| "composer-draft-not-saved".into())
                .text_color(amber)
                .child(rules::DRAFT_NOT_SAVED)
                .into_any_element()
        } else if let Some(n) = self.model.invisible_notice() {
            div()
                .debug_selector(|| "composer-invisible-notice".into())
                .child(n.to_owned())
                .into_any_element()
        } else if let Some(n) = self.model.voice().footer_notice() {
            self.voice_notice(n, text, cx)
        } else if let Some((hint, state)) = self.model.hint() {
            match state {
                HintState::Active => div()
                    .id("composer-hint")
                    .debug_selector(|| "composer-keyword-hint-active".into())
                    .flex()
                    .gap(px(4.))
                    .text_color(h(c.accent))
                    .child(hint.label)
                    .child(div().text_color(muted70).child("\u{b7} ignore"))
                    // PromptInput.tsx:2413-2423.
                    .tooltip(tip(rules::HINT_DISMISS_TITLE.into()))
                    .pressable(
                        Role::Button,
                        format!("{} \u{b7} ignore", hint.label),
                        c.accent,
                    )
                    .keeps_focus()
                    .aria_description(rules::HINT_DISMISS_TITLE)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.model.dismiss_hint();
                        cx.notify();
                    }))
                    .a11y()
                    .into_any_element(),
                HintState::Ignored => div()
                    .id("composer-hint")
                    .debug_selector(|| "composer-keyword-hint-ignored".into())
                    .flex()
                    .gap(px(4.))
                    .text_color(h(c.muted))
                    .child(hint.ignored_label.unwrap_or_default())
                    .child(div().text_color(muted70).child("\u{b7} undo"))
                    // PromptInput.tsx:2424-2440.
                    .tooltip(tip(rules::HINT_RESTORE_TITLE.into()))
                    .pressable(
                        Role::Button,
                        format!("{} \u{b7} undo", hint.ignored_label.unwrap_or_default()),
                        c.accent,
                    )
                    .keeps_focus()
                    .aria_description(rules::HINT_RESTORE_TITLE)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.model.restore_hint();
                        cx.notify();
                    }))
                    .a11y()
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
                            .hover(|d| d.text_color(h(c.foreground)))
                            .child(rules::SEND_NOW_HINT)
                            // PromptInput.tsx:2453-2466. Its `title`
                            // (:2457-2461, the send-all wording: the click
                            // is the send-all, as with `onSendAllQueuedNow`)
                            // is "(Ctrl+Enter)" on every platform.
                            .tooltip(tip(SEND_ALL_TITLE.into()))
                            .pressable(Role::Button, rules::SEND_NOW_HINT, c.accent)
                            .keeps_focus()
                            .aria_description(SEND_ALL_TITLE)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.act(window, cx, Composer::queue_send_all);
                            }))
                            .a11y(),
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

    fn sudo_modal(
        &self,
        c: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cmd = self.model.sudo_prompt()?.to_owned();
        let running = self.model.bash_running();
        let vp = window.viewport_size();
        let card = div()
            .id("composer-sudo-card")
            .debug_selector(|| "composer-sudo-card".into())
            .w_full()
            .max_w(px(448.))
            .rounded(px(16.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .p(px(16.))
            .shadow_xl()
            .flex()
            .flex_col()
            .gap(px(8.))
            // Clicking outside the card cancels it (`e.target === e.currentTarget`,
            // PromptInput.tsx:2517-2520).
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.cancel_sudo(window, cx);
            }))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Run with sudo"),
            )
            .child(
                div()
                    .id("composer-sudo-command")
                    .debug_selector(|| "composer-sudo-command".into())
                    .tooltip(tip("Command to run with sudo".into()))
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
            // Named by its placeholder, as the TS's `<input>` is
            // (`focus:border-[var(--accent)]`, PromptInput.tsx:2554).
            .child(
                sudo_input_frame(
                    c,
                    self.sudo.read(cx).focus_handle(cx).is_focused(window),
                    running,
                )
                .child(
                    Input::new(&self.sudo)
                        .appearance(false)
                        .px(px(8.))
                        .py(px(6.))
                        .font_family(fonts::MONO)
                        .text_size(px(14.))
                        .text_color(h(c.foreground))
                        .aria_label(SUDO_FIELD_LABEL)
                        .disabled(running),
                ),
            )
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
                            .hover(|d| d.text_color(h(c.foreground)))
                            .child("Cancel")
                            .pressable(Role::Button, "Cancel", c.accent)
                            .keeps_focus()
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.cancel_sudo(window, cx);
                            }))
                            .a11y(),
                    )
                    .child(
                        div()
                            .id("composer-sudo-run")
                            .debug_selector(|| "composer-sudo-run".into())
                            .px(px(12.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(a(step("amber-500"), 40.))
                            .bg(a(step("amber-500"), 15.))
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(h(step("amber-300")))
                            .child(sudo_run_label(running))
                            // `disabled={running}` with
                            // `disabled:opacity-50` (:2569-2571): named,
                            // no press, no Tab stop, so a second Enter
                            // or click cannot send again (U22g4).
                            .map(|d| {
                                if running {
                                    d.opacity(0.5)
                                } else {
                                    d.hover(|d| d.bg(a(step("amber-500"), 25.)))
                                }
                            })
                            .keeps_focus()
                            .clickable_or_disabled(
                                running,
                                Role::Button,
                                sudo_run_label(running),
                                c.accent,
                                cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.submit_sudo(window, cx);
                                }),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(h(c.muted))
                    .child("The password is sent once over a local request and never persisted."),
            );
        Some(
            // `role="dialog" aria-modal="true" aria-label="Enter sudo
            // password"` over a `fixed inset-0 bg-black/40` backdrop
            // (SudoPasswordModal, PromptInput.tsx:2511-2520, U22g4a):
            // clicking the backdrop or pressing Escape cancels; Tab and
            // Shift-Tab stay inside it (gpui-base's focus trap: the field,
            // Cancel, Run, U22g4).
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(point(px(0.), px(0.)))
                    .child(
                        div()
                            .id("composer-sudo-modal")
                            .role(Role::Dialog)
                            .aria_label(SUDO_LABEL)
                            .debug_selector(|| "composer-sudo-modal".into())
                            .occlude()
                            .w(vp.width)
                            .h(vp.height)
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(a(step("black"), 40.))
                            .px(px(16.))
                            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                                if ev.keystroke.key == "escape"
                                    && !ev.keystroke.modifiers.modified()
                                {
                                    this.cancel_sudo(window, cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .child(card)
                            .focus_trap("composer-sudo-modal", &self.sudo_trap)
                            .a11y_modal(true),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// `height`: the text area's fixed height this frame, if it has one:
    /// the resize handle's pin, else 320 px when [`Self::fit_editor`] says
    /// the draft is taller than that.
    fn frame(
        &mut self,
        c: &Colors,
        text: f32,
        height: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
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
        // drag-over border and background.
        let drag = composer_frame(
            &tokens,
            &ComposerState {
                drag_over: true,
                ..state
            },
        );
        let wide = self.wide_drop_target;
        let pending = self.view.pending;
        let now = cx.background_executor().now();
        let session = self.model.session_id().map(str::to_owned);
        // The first draw swaps nothing, nor does another chat's box. (A new
        // chat gets its id while its first turn starts.)
        let same_chat = self
            .end_swap
            .as_ref()
            .is_some_and(|s| s.session.is_none() || s.session == session);
        let at = match &self.end_swap {
            Some(s) if same_chat && s.pending == pending => s.at,
            _ => same_chat.then_some(now),
        };
        self.end_swap = Some(EndSwap {
            pending,
            session,
            at,
        });
        let held = self.model.voice_send_held();
        let send_disabled = held || self.model.send_button_disabled(&self.view);
        let send_title = if held { SEND_HELD_TITLE } else { SEND_TITLE };
        let amber400 = h(step("amber-400"));
        let chip = bash.then(|| {
            div()
                .id("composer-bash-chip")
                .debug_selector(|| "composer-bash-chip".into())
                .h(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(a(step("amber-500"), 40.))
                .bg(a(step("amber-500"), 10.))
                .px(px(8.))
                .font_family(fonts::MONO)
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(amber400)
                .when(self.model.bash_running(), |d| {
                    d.children(
                        icon("Hourglass", 12., amber400).map(|i| spinning(i, "composer-bash-spin")),
                    )
                })
                .child("BASH")
                .tooltip(tip(
                    "Bash mode \u{2014} Enter runs locally, not as a prompt".into(),
                ))
        });
        let weak = cx.entity().downgrade();
        // A `<textarea>` with no label: named by its placeholder.
        let editor = Textarea::new(&self.editor)
            .aria_label(self.placeholder)
            .appearance(false)
            .disabled(self.disabled)
            .on_paste(move |item, window, cx| {
                weak.update(cx, |v, cx| v.paste(item, window, cx))
                    .unwrap_or(false)
            });
        // `leading-[1.7]` goes on the text area itself: gpui-component's
        // input sets its own 1.25rem line height and only its own style
        // refinement overrides that, so a line height on a parent is lost.
        let editor = editor
            .text_size(px(editor_font(text, bash)))
            .line_height(gpui_kit::relative(EDITOR_LEADING))
            .when(bash, |e| e.font_family(fonts::MONO))
            // `dir="auto"`, one direction for the whole message (GF134).
            .when(gpui_kit::base::is_rtl_text(self.model.value()), |e| {
                e.text_right()
            });
        // A `<textarea>` has no padding (PromptInput.tsx:2242): the
        // extra-small input is gpui-component's only size with none above
        // and below its rows, and its text size is overridden above. Past
        // 320 px the box is that height exactly (`fit_editor`), and a
        // pinned one is its pin whatever it holds (`autosize`,
        // PromptInput.tsx:839-845).
        let editor = editor
            .xsmall()
            .when_some(height, |e, height| e.h(px(height)));
        let queue_btn = pending.then(|| {
            div()
                .id("composer-queue")
                .debug_selector({
                    let s = self.sel("composer-queue");
                    move || s
                })
                .h(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded_full()
                .border_1()
                .border_color(a(c.accent, 40.))
                .bg(a(c.accent, 15.))
                .px(px(12.))
                .text_size(px(12.))
                .text_color(h(c.accent))
                .children(icon("Hourglass", 14., h(c.accent)))
                .child("Queue")
                // PromptInput.tsx:2284-2298 (`disabled`: no tab stop; a
                // disabled button still shows its `title`).
                .tooltip(tip(QUEUE_TITLE.into()))
                .aria_description(QUEUE_TITLE)
                .map(|d| {
                    if send_disabled {
                        d.opacity(0.4).cursor_not_allowed()
                    } else {
                        // `active:scale-95`: see `pressed`; the text and the
                        // width are the padding's.
                        d.hover(|d| d.bg(a(c.accent, 25.)))
                            .active(|d| d.h(px(30.)).my(px(1.)).px(px(10.)).mx(px(2.)))
                    }
                })
                .keeps_focus()
                .clickable_or_disabled(
                    send_disabled,
                    Role::Button,
                    "Queue",
                    c.accent,
                    cx.listener(|this, _, window, cx| this.submit(window, cx)),
                )
        });
        let end_btn = if pending {
            div()
                .id("composer-interrupt")
                .debug_selector({
                    let s = self.sel("composer-interrupt");
                    move || s
                })
                .size(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(a(step("red-500"), 90.))
                .hover(|d| d.bg(h(step("red-500"))))
                .active(pressed)
                .children(icon("Square", 14., gpui_kit::white()))
                // PromptInput.tsx:2300-2311. The ring is the foreground's:
                // the accent's would not show on a filled button.
                .tooltip(tip(INTERRUPT_TITLE.into()))
                .pressable(Role::Button, INTERRUPT_TITLE, c.foreground)
                .keeps_focus()
                .on_click(cx.listener(|this, ev, window, cx| {
                    if !this.end_just_swapped(ev, cx) {
                        this.interrupt(window, cx);
                    }
                }))
                .a11y_disabled(false)
        } else {
            div()
                .id("composer-send")
                .debug_selector({
                    let s = self.sel("composer-send");
                    move || s
                })
                .size(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(h(c.accent))
                .children(icon("ArrowUp", 16., gpui_kit::white()))
                // PromptInput.tsx:2312-2325 (`disabled`: no tab stop; a
                // disabled button still shows its `title`).
                .tooltip(tip(send_title.into()))
                .map(|d| {
                    if send_disabled {
                        d.opacity(0.4).cursor_not_allowed()
                    } else {
                        d.hover(|d| d.opacity(0.9)).active(pressed)
                    }
                })
                .keeps_focus()
                .clickable_or_disabled(
                    send_disabled,
                    Role::Button,
                    send_title,
                    c.foreground,
                    cx.listener(|this, ev, window, cx| {
                        if !this.end_just_swapped(ev, cx) {
                            this.submit(window, cx);
                        }
                    }),
                )
        };
        div()
            .debug_selector({
                let s = self.sel("composer-frame");
                move || s
            })
            .flex()
            .items_end()
            .gap(px(8.))
            .rounded(px(16.))
            .border_1()
            .border_color(h(frame.border))
            .bg(h(frame.background))
            .when(!wide, |d| {
                d.drag_over::<ExternalPaths>(move |s, _, _, _| {
                    s.border_color(h(drag.border)).bg(h(drag.background))
                })
            })
            .px(px(12.))
            .py(px(8.))
            .children(chip)
            .child(
                div()
                    .id("composer-attach")
                    .debug_selector({
                        let s = self.sel("composer-attach");
                        move || s
                    })
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .hover(|d| d.bg(h(c.panel)))
                    .children(icon("Paperclip", 16., h(c.muted)))
                    // PromptInput.tsx:2097: an icon button, named by its
                    // `title`.
                    .tooltip(tip(ATTACH_TITLE.into()))
                    .pressable(Role::Button, ATTACH_TITLE, c.accent)
                    .keeps_focus()
                    .on_click(cx.listener(|this, _, window, cx| this.pick_files(window, cx)))
                    .a11y(),
            )
            .child(
                div()
                    .debug_selector({
                        let s = self.sel("composer-input");
                        move || s
                    })
                    .flex_1()
                    .min_w_0()
                    .text_color(h(c.foreground))
                    // The input's own side padding hangs outside the slot,
                    // so the text starts at the slot's edge as in the TS.
                    .child(div().mx(px(-EDITOR_PAD_X)).child(editor)),
            )
            .children(self.mic_button(cx))
            .children(queue_btn)
            .child(end_btn)
    }
}

/// The sudo card's submit button's text (PromptInput.tsx:2573).
fn sudo_run_label(running: bool) -> &'static str {
    if running { "Running\u{2026}" } else { "Run" }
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
            Menu::SlashArg(m) => ("slash-arg", m.hi.unwrap_or(0), m.hi.unwrap_or(0) + 1),
            Menu::At(m) => ("at", m.hi, m.hi + 1 + usize::from(m.error.is_some())),
            Menu::Emoji(m) => ("emoji", m.hi, m.hi + 1),
        };
        if self.scrolled_to != Some((kind, hi)) {
            self.scrolled_to = Some((kind, hi));
            self.menu_scroll.scroll_to_item(child);
        }
        // A ListBox named by its header; its rows are the options.
        let (id, name, max_h, body) = match menu {
            Menu::Slash(m) => (
                "composer-slash-picker",
                crate::slash::HEADER,
                384.,
                self.slash_menu(m, c, cx),
            ),
            Menu::SlashArg(m) => (
                "composer-slash-arg-picker",
                "Arguments \u{b7} Tab to complete",
                288.,
                self.slash_arg_menu(m, c, cx),
            ),
            Menu::At(m) => (
                "composer-at-picker",
                crate::mention::HEADER,
                288.,
                self.at_menu(m, c, cx),
            ),
            Menu::Emoji(m) => (
                "composer-emoji-picker",
                crate::emoji::HEADER,
                288.,
                self.emoji_menu(m, c, cx),
            ),
        };
        Some(
            deferred(
                div()
                    .id(id)
                    .role(Role::ListBox)
                    .aria_label(name)
                    .debug_selector(move || id.into())
                    .occlude()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_full()
                    .mb(px(8.))
                    .max_h(px(max_h))
                    .overflow_y_scroll()
                    .scroll_focus_into_view(&self.menu_scroll)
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
    /// An option of the picker's ListBox: `name`d, `selected` while
    /// highlighted, the `i`th of `count`; a screen reader's press picks it.
    /// It takes no focus and makes no active-descendant claim (see the
    /// module docs).
    #[allow(clippy::too_many_arguments)]
    fn menu_row(
        &self,
        id: (&'static str, usize),
        i: usize,
        count: usize,
        name: String,
        selected: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<Div> {
        let weak = cx.entity().downgrade();
        div()
            .id(id)
            .role(Role::ListBoxOption)
            .aria_label(name)
            .aria_selected(selected)
            .aria_position_in_set(i + 1)
            .aria_size_of_set(count)
            .on_a11y_action(gpui_kit::accesskit::Action::Click, move |_, window, cx| {
                weak.update(cx, |this, cx| this.pick_row(i, window, cx))
                    .ok();
            })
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
        let count = m.rows.len();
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
                            .id("composer-slash-builtin-badge")
                            .debug_selector(|| "composer-slash-builtin-badge".into())
                            .tooltip(tip("Built into Claude Code".into()))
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
                    self.menu_row(
                        ("slash-row", i),
                        i,
                        count,
                        format!("/{}", s.name),
                        selected,
                        c,
                        cx,
                    )
                    .aria_description(s.description.clone())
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
                    )
                    .a11y(),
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
            // `role="alert"` (AtMentionPicker.tsx:204).
            div()
                .id("composer-at-search-error")
                .a11y_message(Message::Alert, Live::Assertive, e.clone())
                .debug_selector(|| "composer-at-search-error".into())
                .px(px(8.))
                .py(px(4.))
                .text_size(px(12.))
                .text_color(h(step("red-300")))
                .child(e)
                .into_any_element()
        });
        let count = m.rows.len();
        let rows = m.rows.into_iter().enumerate().map(|(i, item)| {
            let selected = i == m.hi;
            let label = item.label().to_owned();
            self.menu_row(("at-row", i), i, count, label, selected, c, cx)
                .when_some(item.aside(), |d, aside| {
                    d.aria_description(aside.to_owned())
                })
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
                .a11y()
                .into_any_element()
        });
        let truncated = m.truncated.then(|| {
            div()
                .id("composer-at-search-truncated")
                .debug_selector(|| "composer-at-search-truncated".into())
                .px(px(8.))
                .py(px(4.))
                .text_size(px(11.))
                .text_color(h(c.muted))
                .child(crate::mention::TRUNCATED_NOTE)
                .into_any_element()
        });
        std::iter::once(header)
            .chain(error)
            .chain(rows)
            .chain(truncated)
            .collect()
    }

    fn slash_arg_menu(
        &self,
        m: SlashArgMenu,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let header = div()
            .flex()
            .px(px(8.))
            .pb(px(4.))
            .pt(px(6.))
            .text_size(px(10.))
            .text_color(h(c.muted))
            .child(
                div()
                    .flex_none()
                    .font_family(fonts::MONO)
                    .child(format!("/{}", m.command.name())),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child("\u{a0}\u{b7} TAB TO INSERT \u{b7} ENTER RUNS AS TYPED"),
            )
            .into_any_element();
        let arrowed = m.hi.is_some();
        let count = m.rows.len();
        let rows = m.rows.into_iter().enumerate().map(|(i, opt)| {
            let selected = m.hi == Some(i);
            let tab_target = !arrowed && i == 0;
            self.menu_row(
                ("slash-arg-row", i),
                i,
                count,
                opt.label.clone(),
                selected,
                c,
                cx,
            )
            .when_some(opt.description.clone(), |d, desc| d.aria_description(desc))
            .debug_selector(move || format!("composer-slash-arg-row-{i}"))
            // The hover is only a tint here: it doesn't move the highlight.
            .when(!selected, |d| {
                let tint = a(c.panel_2, 60.);
                d.hover(move |s| s.bg(tint))
            })
            .items_start()
            .py(px(6.))
            .child(if tab_target {
                Self::pointer(true, c).text_color(a(c.muted, 50.))
            } else {
                Self::pointer(selected, c)
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .items_baseline()
                            .gap(px(8.))
                            .font_family(fonts::MONO)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(14.))
                                    .line_height(px(20.))
                                    .child(opt.label.clone()),
                            )
                            .when(opt.label != opt.value, |d| {
                                d.child(
                                    div()
                                        .debug_selector(move || format!("slash-arg-value-{i}"))
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.))
                                        .text_color(h(c.muted))
                                        .child(opt.value.clone()),
                                )
                            }),
                    )
                    .children(opt.description.filter(|d| *d != opt.value).map(|desc| {
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(h(c.muted))
                            .child(desc)
                    })),
            )
            .when(opt.current, |d| {
                d.child(
                    div()
                        .flex_none()
                        .mt(px(4.))
                        .children(icon("Check", 12., h(c.accent))),
                )
            })
            // Nothing arrowed yet: Tab inserts the first row, and Enter
            // still runs what was typed.
            .when(tab_target, |d| {
                d.child(
                    div()
                        .debug_selector(|| "slash-arg-tab-hint".into())
                        .flex_none()
                        .mt(px(2.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(h(c.border))
                        .px(px(4.))
                        .font_family(fonts::MONO)
                        .text_size(px(9.))
                        .line_height(px(16.))
                        .text_color(a(c.muted, 70.))
                        .child("Tab"),
                )
            })
            .a11y()
            .into_any_element()
        });
        std::iter::once(header).chain(rows).collect()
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
        let count = m.rows.len();
        let rows = m.rows.into_iter().enumerate().map(|(i, (name, emoji))| {
            // The option's text (EmojiShortcodePicker.tsx:91-110).
            let label = format!("{emoji} :{name}:");
            self.menu_row(("emoji-row", i), i, count, label, i == m.hi, c, cx)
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
                .a11y()
                .into_any_element()
        });
        std::iter::once(header).chain(rows).collect()
    }
}

impl ComposerView {
    /// Fits the text area's rows to a new font (the Chat size, the fluid
    /// size of a wider window, or bash mode's mono).
    ///
    /// gpui-component wraps the text again in the frame that draws the
    /// new font, but counts the box's rows only on an edit or a width
    /// change: a draft already in the box kept its old height until the
    /// next keystroke (U21c2e). So after the frame that drew the new font,
    /// `set_auto_grow` counts the rows again, with the cap that font's
    /// line box gives ([`editor_rows`]).
    ///
    /// Returns whether the draft is taller than the TS's 320 px
    /// ([`editor_capped`]), from the rows the last layout wrapped it into.
    /// A layout that wraps it again (a new width or font) only asks for a
    /// new frame when the box's own row count changes, which it does not
    /// past the cap: so after each frame the count is read again, and a
    /// different answer asks for the next frame.
    fn fit_editor(&mut self, chat_text: f32, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let font = editor_font(chat_text, self.model.is_bash_mode());
        let wrapped = |this: &Self, cx: &App| this.editor.read(cx).display_map().wrap_row_count();
        let capped = editor_capped(wrapped(self, cx), font);
        let refit = self.editor_fit != Some(font);
        self.editor_fit = Some(font);
        // After this frame: its prepaint is what wraps at the new font.
        cx.defer_in(window, move |this, _, cx| {
            if refit {
                let rows = this.grow_rows(font);
                this.editor.update(cx, |e, cx| e.set_auto_grow(1, rows, cx));
                cx.notify();
            } else if editor_capped(wrapped(this, cx), font) != capped {
                cx.notify();
            }
        });
        capped
    }
}

impl Render for ComposerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The sudo card's field takes focus on mount (PromptInput.tsx:2507,
        // an effect: this frame), then the queued focus frames land.
        let sudo_up = self.model.sudo_prompt().is_some();
        if sudo_up && !self.sudo_shown {
            // A `disabled` field takes no focus (`disabled={running}`,
            // :2547): the card itself does then, so its Tab trap holds.
            if self.model.bash_running() {
                window.focus(&self.sudo_trap, cx);
            } else {
                let f = self.sudo.read(cx).focus_handle(cx);
                window.focus(&f, cx);
            }
        }
        self.sudo_shown = sudo_up;
        self.land_focus(window, cx);
        let c = self.colors();
        let (col, text) = density::chat_column(window.viewport_size().width, self.chat_size);
        let text = f32::from(text);
        let capped = self.fit_editor(text, window, cx);
        let column = |d: Div| d.w_full().max_w(col).mx_auto();
        let suggestions = self.suggestions(&c, text, cx);
        let queue = self.queue_strip(&c, cx);
        let toast = self.toast.clone().map(|t| {
            div()
                .id("composer-toast")
                .a11y_message(Message::Status, Live::Polite, t.clone())
                .debug_selector(|| "composer-toast".into())
                .mb(px(6.))
                .px(px(4.))
                .text_size(px(12.))
                .text_color(h(c.muted))
                .child(t)
        });
        let sudo = self.sudo_modal(&c, window, cx);
        let menu = self.menu(&c, cx);
        if menu.is_none() {
            self.scrolled_to = None;
        }
        let height = self
            .user_max
            .map(|h| h as f32)
            .or(capped.then_some(EDITOR_MAX_PX));
        let frame = self.frame(&c, text, height, window, cx);
        let handle = self.resize_handle(&c, window, cx);
        let resize_listeners = self.resize_listeners(cx);
        let footer = self.footer(&c, text, cx);
        let chips = self.chips(&c, cx);
        let lightbox = self.lightbox_view(window, cx);
        let wide = self.wide_drop_target;
        div()
            .id("composer")
            // Names the composer in the focus path, around the box and
            // its controls alike (U22g): no binding reads it.
            .key_context(KEY_CONTEXT)
            .debug_selector({
                let s = self.sel("composer");
                move || s
            })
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
            // ChatSurface's "Message queued." live region
            // (ChatSurface.tsx:2318), `sr-only`.
            .children(resize_listeners)
            .child(sr_status(QUEUE_LIVE_ID, self.model.announcement()))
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
                            .child(handle)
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
        let sel = self.sel("composer-images");
        let chips = images.into_iter().enumerate().map(|(i, im)| {
            let thumb = self
                .thumbs
                .entry(im.id.clone())
                .or_insert_with(|| {
                    let bytes = intake::base64_decode(&im.data)?;
                    let format = picture_format(&bytes, &[&im.media_type])?;
                    let image = Arc::new(Image::from_bytes(format, bytes));
                    Some(Picture::open(image, CHIP, cx))
                })
                .clone();
            let ordinal = rules::num_text(im.ordinal);
            let id = im.id.clone();
            let zoom = im.id.clone();
            let muted = h(c.muted);
            // A picture that can't be drawn.
            let broken = move || {
                div()
                    .debug_selector(move || format!("composer-image-broken-{i}"))
                    .size(px(56.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(icon("ImageIcon", 20., muted))
                    .into_any_element()
            };
            let picture = match thumb {
                Some(t) => t
                    .img()
                    .size(px(56.))
                    .rounded(inner_radius(px(6.), px(1.)))
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(broken)
                    .into_any_element(),
                None => broken(),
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
                        .hover(|d| d.opacity(0.9))
                        // PromptInput.tsx:1979.
                        .tooltip(tip(format!("Click to zoom \u{b7} [Image #{ordinal}]")))
                        .child(picture)
                        // An image button, named by its `title`. The ring
                        // is claudius-a11y's outer one: the picture covers
                        // an inset one (`focus-visible:ring-2`, :1980).
                        .pressable(
                            Role::Button,
                            format!("Click to zoom \u{b7} [Image #{ordinal}]"),
                            Ring::from(c.accent).outer(),
                        )
                        .keeps_focus()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_lightbox(&zoom, cx);
                            this.lightbox_loan =
                                Some(FocusLoan::take(&this.lightbox_focus, window, cx));
                        }))
                        .a11y(),
                )
                .child(
                    div()
                        .id(("composer-image-remove", i))
                        .debug_selector(move || format!("composer-image-remove-{i}"))
                        // The X is its own `<button>` over the thumbnail's
                        // corner (PromptInput.tsx:1990-1996): a press on it
                        // is not one on the thumbnail under it, which
                        // would open the lightbox and take the focus there
                        // (U22g2). GPUI clicks every hitbox under the
                        // pointer unless the upper one occludes.
                        .occlude()
                        .absolute()
                        .top(px(-6.))
                        .right(px(-6.))
                        .rounded_full()
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel))
                        .p(px(2.))
                        .children(icon("X", 12., h(c.muted)))
                        .hover(move |d| d.text_color(red400))
                        // PromptInput.tsx:1992.
                        .tooltip(tip(format!("Remove [Image #{ordinal}]")))
                        .pressable(Role::Button, format!("Remove [Image #{ordinal}]"), c.accent)
                        .keeps_focus()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.remove_image(&id, window, cx);
                        }))
                        .a11y(),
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
                .debug_selector(move || sel)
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
                        .child(images_caption(n)),
                )
                .into_any_element(),
        )
    }
}

impl ComposerView {
    /// The open chip's image over the window: claudius-chat's
    /// [`image_lightbox`] (ImageLightbox.tsx:33), as the transcript's
    /// thumbnails open it (U05n).
    fn lightbox_view(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(id) = self.lightbox.clone() else {
            self.lightbox_picture = None;
            return None;
        };
        let Some(im) = self.model.images().iter().find(|im| im.id == id).cloned() else {
            // The image went (removed, sent): nothing to show.
            self.lightbox = None;
            self.lightbox_picture = None;
            return None;
        };
        self.lightbox_window = Some(window.window_handle());
        let thumb = self.thumbs.get(&id).cloned().flatten();
        self.lightbox_picture = thumb.map(|t| t.full(cx));
        let this = cx.entity().downgrade();
        Some(image_lightbox(
            "composer-lightbox",
            self.lightbox_picture.clone(),
            Some(lightbox::label(im.ordinal).into()),
            &self.lightbox_focus,
            window,
            move |_, cx| {
                let _ = this.update(cx, |v, cx| v.close_lightbox(cx));
            },
        ))
    }
}

impl gpui_kit::Focusable for ComposerView {
    fn focus_handle(&self, cx: &gpui_kit::App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

fn sudo_input_border_color(c: &Colors, focused: bool) -> Hsla {
    if focused { h(c.accent) } else { h(c.border) }
}

/// The sudo password field's frame (`PromptInput.tsx:2554`):
/// `rounded-md border border-[var(--border)] bg-[var(--panel-2)]
/// focus:border-[var(--accent)] focus:outline-none disabled:opacity-60`.
fn sudo_input_frame(c: &Colors, focused: bool, running: bool) -> Div {
    div()
        .debug_selector(|| "composer-sudo-input".into())
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_color(sudo_input_border_color(c, focused && !running))
        .bg(h(c.panel_2))
        .when(running, |d| d.opacity(0.6))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sudo_input_frame_switches_border_to_accent_when_focused() {
        let p = Tokens::of(ThemeName::Dark).palette;
        let c = Colors {
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        };
        let unfocused = sudo_input_frame(&c, false, false).style().clone();
        assert_eq!(unfocused.border_color, Some(h(c.border)));
        assert_eq!(unfocused.opacity, None);

        let focused = sudo_input_frame(&c, true, false).style().clone();
        assert_eq!(focused.border_color, Some(h(c.accent)));
        assert_eq!(focused.opacity, None);

        // Disabled (`running`) stays `--border` and dims to 0.6 even if focused.
        let disabled = sudo_input_frame(&c, true, true).style().clone();
        assert_eq!(disabled.border_color, Some(h(c.border)));
        assert_eq!(disabled.opacity, Some(0.6));
    }
}
