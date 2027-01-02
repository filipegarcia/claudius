//! [`Composer`]: `components/chat/PromptInput.tsx`'s state and handlers as
//! a pure state machine, with the slice of `ChatSurface.tsx` that wires it
//! (the queue strip's Edit lift and the lifted-prompt history, the
//! suggestion pick, the prompt color load).
//!
//! The model never performs I/O. Every entry point returns the [`Out`]s
//! the TS would cause, in its order: a session action ([`Out::Call`]), one
//! of the composer's own requests ([`Out::Fetch`]: the draft row, `!`-mode
//! bash, the prompt color), a timer ([`Out::SetTimer`] / [`Out::ClearTimer`])
//! or a toast ([`Out::Notice`]). The host reports each outcome back with
//! the id it carried: [`Composer::call_resolved`], [`Composer::fetch_settled`],
//! [`Composer::timer_fired`].
//!
//! **Render and effects.** React re-renders after the handlers and then
//! runs the effects whose deps changed. Entry points end with
//! [`Composer::commit`], which runs the two effects the composer's state
//! feeds: the debounced draft save (deps `[sessionId, value, images]`) and
//! nothing else (focus and autosize are the view's). The session switch
//! (`sessionId` changing) is [`Composer::bind`].
//!
//! **Text and caret.** `value` is the editor's text; offsets are UTF-8
//! byte offsets into it (the TS's UTF-16 ones map one to one, every
//! character the rules look at is ASCII). The view mirrors the editor into
//! the model on every edit ([`Composer::edited`]) and applies the model's
//! own writes (a send clearing the box, a recalled prompt) when
//! [`Composer::text_rev`] moves, with the caret at [`Composer::caret`].
//!
//! **Pickers (U07b).** [`Composer::refresh_picker_state`] fills
//! [`PickerState`] from the token under the caret on every write;
//! `menus.rs` mounts the slash / `@` / `:emoji` picker it opens (its
//! highlight, the `@` search and agent list), takes the keys it takes
//! before the rules below, and hands the view the [`Menu`] to draw. The
//! command list (`useSdkCommands`) loads on [`Composer::bind`], the cwd and
//! the emoji setting arrive through [`Composer::observe`].
//!
//! **Attachments (U07c).** [`Composer::ingest`] is `ingestFiles`: an image
//! (a clipboard image, a dropped or picked file) gets the next ordinal and
//! its `[Image #N] ` token at the caret, an oversized one the toast, any
//! other file an `@path` mention; [`Composer::remove_image`] is a chip's X.
//! [`Composer::paste_text`] is `onPaste`'s text half: the invisible strip,
//! and a large paste's range, which the layout effect
//! ([`Composer::commit`]'s first step) keeps current through every edit
//! and a send turns into `inline_pastes`. The paste ranges ride the
//! cleared-draft and failed-send stashes as the TS's do (the server draft
//! keeps text and images only).
//!
//! **Voice (U07c3).** The model owns `useVoice`'s state
//! ([`crate::voice::Voice`]): [`Composer::toggle_voice`] is the mic
//! button, the hook's events come back through [`Composer::voice_stream`]
//! and friends, a transcript joins onto the typed text (`baseRef`) as a
//! model write that counts as typing, and every send path stops dictation
//! first (CC 2.1.311). What the host runs leaves as [`Out::Voice`].
//! A picked slash command is inserted as the TS inserts it.
//!
//! **Dispatch (U07d).** A send goes through ChatSurface's `handleSend`
//! ([`crate::dispatch::handle_send`]): a slash command runs natively, goes
//! to the SDK flagged as one, or toasts; a pending ask is declined; a
//! message sent mid-turn announces "Message queued." What the host does
//! (the help overlay, a page, the picker, the clipboard, ...) leaves as
//! [`Out::Host`]; the session's half of the facts arrives through
//! [`Composer::set_facts`] before a send.

use std::collections::HashMap;

use claudius_agent::js;
use claudius_client::AttachedImage;
use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest, TimerId};
use claudius_client::state::ChatState;
use claudius_client::types::{DisplayBlock, Role};
use claudius_theme::prompt::{PromptColor, PromptColorState};
use serde_json::{Value, json};

use crate::cleared::{ClearedFrom, SessionStorage};
use crate::dispatch::{self, Action, SendFacts, Settled, Then};
use crate::intake::{self, PasteRange, PendingPaste};
use crate::rules::{
    self, FailedSendPlacement, LiftedPrompt, NoticePlacement, PendingDraft, encode_uri_component,
};
use crate::target::{Outgoing, SessionCall};
use crate::voice::{self, Dictation, PendingVoiceSend, Voice};
use crate::{emoji, mention, slash, slash_args};

mod dictation;
mod menus;

pub use menus::{AtMenuView, EmojiMenu, Menu, SlashArgMenu, SlashMenu, SlashRow};

/// The debounced draft save's delay (PromptInput.tsx:775).
pub const DRAFT_SAVE_MS: f64 = 500.0;
/// Double Escape's window (PromptInput.tsx:1440).
pub const DOUBLE_ESCAPE_MS: f64 = 500.0;
/// No Escape to pair with: `lastEscapeRef`'s `0` (PromptInput.tsx:420,
/// and the reset after a double, :1454) on the TS's clock. That clock is
/// `performance.now()`, which counts from the page's load, not from
/// PromptInput's mount: the page has been up longer than 500 ms by the
/// time the box can take a key (a remount after a route change keeps the
/// clock), so `now - 0` is never a double. The view's clock starts with
/// the view, where `0` would make an Escape in its first 500 ms a double;
/// minus infinity keeps the TS's outcome on any clock (U07m).
pub const NO_ESCAPE: f64 = f64::NEG_INFINITY;
/// The invisible-characters notice's life (PromptInput.tsx:1316).
pub const NOTICE_MS: f64 = 4000.0;
/// `announce`'s delay before the live region speaks, and its life
/// (ChatSurface.tsx:1924).
pub const ANNOUNCE_DELAY_MS: f64 = 100.0;
pub const ANNOUNCE_MS: f64 = 5000.0;

const JSON_HEADERS: &[(&str, &str)] = &[("Content-Type", "application/json")];

/// What the composer asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// A session action. `token` is set when its promise's value matters:
    /// report it with [`Composer::call_resolved`].
    Call {
        token: Option<u64>,
        call: SessionCall,
    },
    /// One of the composer's own requests; report it with
    /// [`Composer::fetch_settled`].
    Fetch(FetchRequest),
    /// `restoreUndelivered`'s "save-to-origin": a message that wasn't sent
    /// goes into `session`'s saved draft, after what is there. Nothing
    /// comes back.
    SaveToDraft {
        session: String,
        text: String,
        images: Vec<AttachedImage>,
    },
    /// `setTimeout(fn, ms)`; report it with [`Composer::timer_fired`].
    SetTimer {
        id: TimerId,
        ms: f64,
    },
    ClearTimer {
        id: TimerId,
    },
    /// `onNotice(message)`: ChatSurface's toast.
    Notice(String),
    /// A box without commands ([`Composer::plain`]) was sent: its text and
    /// pictures, for the host.
    Submit {
        text: String,
        images: Vec<AttachedImage>,
    },
    /// `showToast(message, ms)` for a time of its own.
    NoticeFor(String, f64),
    /// A slash command's host half (U07d): an overlay, a page, a picker,
    /// the clipboard, ...
    Host(dispatch::Host),
    /// What voice dictation does (U07c3): the stream, the microphone, a
    /// chunk or close POST. Report back through [`Composer::voice_stream`],
    /// [`Composer::voice_audio`], [`Composer::voice_chunk_settled`] and
    /// [`Composer::voice_capture_failed`]. Never a
    /// [`voice::VoiceOut::Transcript`]: the model applies those itself.
    Voice(voice::VoiceOut),
}

/// The bound session as the composer reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionView {
    pub session_id: Option<String>,
    /// `session.resting`: a restored tab, without a live session.
    pub resting: bool,
    pub ready: bool,
    pub pending: bool,
    /// `sendDisabled`: `capBreached || session.readOnly` (read-only is the
    /// tab-claim lock; the cost cap is the host's, U07g:
    /// `ComposerView::set_send_paused`).
    pub send_disabled: bool,
    pub queue: Vec<QueuedRow>,
    pub sdk_queued_turns: f64,
    pub suggestions: Vec<String>,
    /// The transcript's user prompts, oldest first (ChatSurface.tsx:2108).
    /// Only for a key that recalls one ([`Self::sent_of`]): empty otherwise.
    pub sent: Vec<rules::SentPrompt>,
    /// The init's `slash_commands` and `skills` (the slash picker's list).
    pub slash_commands: Vec<String>,
    pub skills: Vec<String>,
    /// `session.cwd` (the `@` search's, and the emoji setting's).
    pub cwd: Option<String>,
    /// `session.model`, `session.effort` and `session.advisorModel`: the
    /// argument menus' `currentModel`, `currentEffort`, `currentAdvisor`.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub advisor_model: Option<String>,
    /// The advisor has turned off: no `/advisor` row, no models for it.
    pub advisor_off: bool,
}

/// A row of the queue strip (`QueuedMessage`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueuedRow {
    pub id: String,
    pub text: String,
    /// CC 2.1.352: held by a Stop, sent after the user's next turn.
    pub held_by_stop: bool,
}

impl SessionView {
    /// The state's user prompts, with their pictures: a copy of them all.
    pub fn sent_of(state: &ChatState) -> Vec<rules::SentPrompt> {
        state
            .messages
            .iter()
            .filter(|m| m.role == Role::User)
            .map(|m| rules::SentPrompt {
                text: m
                    .blocks
                    .iter()
                    .map(|b| match b {
                        DisplayBlock::Text { text, .. } => text.as_str(),
                        _ => "",
                    })
                    .collect(),
                at: m.created_at,
                images: m.images.clone().unwrap_or_default(),
            })
            .collect()
    }

    /// What `useSession()` hands the composer, read off the state, without
    /// the sent prompts ([`Self::sent`]).
    pub fn of(state: &ChatState) -> SessionView {
        let queue = state
            .queue
            .iter()
            .map(|q| QueuedRow {
                id: q.get("id").and_then(Value::as_str).unwrap_or("").to_owned(),
                text: q
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                held_by_stop: q
                    .get("heldByStop")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
            .collect();
        SessionView {
            session_id: state.session_id.clone(),
            resting: state.resting(),
            ready: state.ready,
            pending: state.pending,
            send_disabled: state.read_only(),
            queue,
            sdk_queued_turns: state.sdk_queued_turns.as_f64().unwrap_or(0.0),
            suggestions: state.prompt_suggestions.clone(),
            sent: Vec::new(),
            slash_commands: state.slash_commands.clone(),
            skills: state.skills.clone(),
            cwd: state.cwd.as_str().map(str::to_owned),
            model: state.model.as_str().map(str::to_owned),
            effort: state.effort.as_str().map(str::to_owned),
            advisor_model: state.advisor_model.clone(),
            advisor_off: !state.advisor_offered(),
        }
    }
}

/// The slash / slash-arg / `@` / `:emoji` menus (U07b, U42): which is open,
/// and the token under the caret.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickerState {
    pub open: bool,
    pub slash_query: Option<String>,
    pub slash_at_start: bool,
    /// CC 2.1.347: byte offset of the `/` sigil that opened the slash menu.
    pub slash_open_start: Option<usize>,
    pub at_query: Option<String>,
    /// CC 2.1.347: byte offset of the `@` sigil that opened the `@` menu.
    pub at_open_start: Option<usize>,
    pub emoji_query: Option<String>,
    /// CC 2.1.335: active argument token for `/model`, `/effort`, `/advisor`, `/color`.
    pub arg_token: Option<slash_args::SlashArgToken>,
}

/// A key press, as `KeyboardEvent` names it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Key {
    /// `e.key`: `"Enter"`, `"ArrowUp"`, `"Escape"`, `"Tab"`, `"c"`, ...
    pub key: String,
    /// `e.code` (`"KeyC"`), when the host knows the physical key.
    pub code: String,
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
    pub shift: bool,
    /// `e.repeat`: keyboard auto-repeat (CC 2.1.330).
    pub repeat: bool,
}

impl Key {
    pub fn named(key: &str) -> Key {
        Key {
            key: key.into(),
            ..Key::default()
        }
    }
}

/// What a key press did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyOutcome {
    /// `preventDefault()`: the editor must not see the key.
    pub handled: bool,
    /// Tab outside a list: the browser moves focus (Shift: backwards).
    pub move_focus: Option<bool>,
    pub out: Vec<Out>,
}

/// The editor's selection when a key arrives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub start: usize,
    pub end: usize,
}

/// A stash ↑ restores (`ClearedDraft`, and the failed-send slot).
#[derive(Clone, Debug, Default, PartialEq)]
struct Stash {
    text: String,
    images: Vec<AttachedImage>,
    /// CC 2.1.326: the paste ranges ride along.
    paste_ranges: Vec<PasteRange>,
}

/// A file `ingestFiles` takes (a clipboard item, a drop, the paperclip's
/// pick), as the host read it.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// A file whose `type` is `image/*`: its name, size and base64 payload
    /// (`None` when the read failed or gave nothing, as `readAsDataURL`'s
    /// `^data:([^;]+);base64,(.+)$` match fails for an empty file).
    Image {
        /// OS path when dropped/pasted from disk (CC 2.1.328: used in `!` bash mode).
        path: Option<String>,
        name: String,
        media_type: String,
        size: u64,
        data: Option<String>,
    },
    /// Any other file: its OS path when the host knows it, and its name.
    File { path: Option<String>, name: String },
}

/// What a plain-text paste asks of the editor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PasteOutcome {
    /// `preventDefault()` and insert this over the selection instead (the
    /// cleaned text, LF line breaks).
    pub insert: Option<String>,
    pub out: Vec<Out>,
}

#[derive(Clone, Debug, PartialEq)]
struct FailedSend {
    session_id: Option<String>,
    stash: Stash,
    /// Its session went away before it was sent, so leaving that session
    /// puts it in its draft; one the server refused waits behind ↑.
    cancelled: bool,
}

/// What a fetch continues with.
#[derive(Clone, Debug, PartialEq)]
enum Req {
    /// The bind's draft GET, for this session.
    Seed(String),
    /// A fire-and-forget PUT / DELETE.
    Ignore,
    /// `sendBash`'s POST: the session and the box it was sent from (never
    /// the password).
    Bash(Option<String>, Stash),
    /// The bind's `GET /prompt-color`.
    Color(String),
    /// `useSdkCommands`' list, for this session.
    Commands(String),
    /// `GET /api/sessions/:id/model` for `SlashArgPicker` (CC 2.1.335).
    Models(String),
    /// The `@` picker's file search.
    FsList,
    /// The `@` picker's agent list, for this session.
    Agents(String),
    /// `useEmojiCompletionEnabled`'s settings read.
    EmojiSetting,
    /// `useSpellcheckEnabled`'s settings read (its own, as the TS's).
    SpellcheckSetting,
    /// A slash command's request (U07d).
    Native(Then),
}

/// What a call's resolution continues with.
#[derive(Clone, Debug, PartialEq)]
enum CallThen {
    /// A typed prompt's `send`: what left, for `restoreUndelivered`.
    Send {
        session_id: Option<String>,
        sent: Stash,
    },
    /// A suggestion pick: nothing (ChatSurface doesn't read it).
    Pick,
    /// The queue strip's Edit (`liftQueued`), on this session.
    Lift { session_id: Option<String> },
    /// A slash command's continuation (U07d).
    Native(Then),
    /// `startGoal`'s `setGoal` (CC 2.1.354): the send waits on it, with
    /// the images the box held at submit (it is empty by then) and, for
    /// `/goal <text>` sent with images, the typed prompt's continuation
    /// (`handleSend` returns the send's outcome).
    Goal {
        then: Then,
        images: Vec<AttachedImage>,
        delivered: Option<Box<CallThen>>,
    },
}

/// The composer.
#[derive(Clone, Debug)]
pub struct Composer {
    /// [`Self::plain`].
    plain: bool,
    value: String,
    caret: usize,
    text_rev: u64,
    images: Vec<AttachedImage>,
    session_id: Option<String>,
    picker: PickerState,
    // ---- inline pastes (PromptInput.tsx:390, UTF-16 offsets) ----
    paste_ranges: Vec<PasteRange>,
    pending_paste: Option<PendingPaste>,
    /// `prevValueRef`: the value the layout effect last saw.
    prev_value: String,
    /// The caret the layout effect reads (UTF-16): the editor's after a
    /// typed edit; `None` (the end) after a model write, where the browser
    /// moved it to the end setting the value.
    effect_caret: Option<usize>,
    // ---- history (PromptInput.tsx:383, CC 2.1.332, CC 2.1.348) ----
    hist: rules::HistoryCursor,
    hist_images_stash: Vec<AttachedImage>,
    /// The exact untouched text of the recalled entry currently on screen,
    /// or `None` once edited or on the live draft (CC 2.1.348).
    hist_shown: Option<String>,
    cleared_draft: Option<Stash>,
    /// Drafts another text took the place of: one under a recalled prompt
    /// that was edited or sent, one under a lifted message (GF756). Plain ↑ in
    /// an empty box brings them back, the last first; leaving the session
    /// puts them in its saved draft. The TS keeps one, and drops it.
    kept_drafts: Vec<Stash>,
    failed_send: Option<FailedSend>,
    /// Undelivered messages of the bound session that came back before its
    /// draft did, with their errors: they join it when it lands.
    unseeded: Vec<(Stash, String)>,
    send_failed: Option<(Option<String>, String)>,
    /// ChatSurface's `liftedHistory`, by session.
    lifted: HashMap<String, Vec<LiftedPrompt>>,
    // ---- drafts (PromptInput.tsx:635) ----
    user_typed: bool,
    seeded_for: Option<String>,
    last_seen_session: Option<String>,
    /// The chat last left for none, and the text and pictures the box had
    /// then (GF420).
    left_with: Option<(String, String, usize)>,
    /// The bound chat's own draft, still in the box from before it was
    /// unbound.
    own_draft: Option<String>,
    pending_draft: Option<PendingDraft>,
    save_timer: Option<TimerId>,
    injection_applied: bool,
    // ---- the rest ----
    /// `lastEscapeRef` (PromptInput.tsx:420): when the last Escape went to
    /// the double-Escape tracker, on the view's clock;
    /// [`NO_ESCAPE`] when none counts.
    last_escape: f64,
    /// A handler's `requestAnimationFrame(() => taRef.current?.focus())`
    /// waiting for the view ([`Composer::take_focus_request`], U07f).
    focus_request: bool,
    sudo_prompt: Option<String>,
    bash_running: bool,
    invisible_notice: Option<String>,
    notice_timer: Option<TimerId>,
    dismissed_hints: Vec<&'static str>,
    ordinal_counter: f64,
    prompt_color: PromptColorState,
    // ---- the pickers (menus.rs) ----
    slash_menu: Option<menus::ListMenu>,
    slash_arg_menu: Option<menus::SlashArgMenuState>,
    at_menu: Option<menus::AtMenu>,
    emoji_menu: Option<menus::ListMenu>,
    /// CC 2.1.331: the `@` query that last settled with 0 rows.
    at_no_rows_for: Option<String>,
    /// `useSdkCommands`' state: the session it loaded for, and its list.
    sdk_commands: Option<(String, Option<Vec<slash::SdkCommand>>)>,
    /// `GET /api/sessions/:id/model` catalog for `SlashArgPicker`.
    models: Option<(String, Vec<slash_args::SlashArgModel>)>,
    slash_arg_ctx: slash_args::SlashArgContext,
    /// Last observed `SessionView` (for deferred sends like held `@` Enter).
    last_view: Option<SessionView>,
    /// `emojiCompletionEnabled` (on until the setting says otherwise).
    emoji_enabled: bool,
    /// The setting effect's dep (`[cwd]`) when it last ran, and its request.
    emoji_dep: Option<Option<String>>,
    emoji_fetch: Option<FetchId>,
    /// `spellcheckEnabled` (on until the setting says otherwise), and its
    /// read, which runs with the emoji one (both `[cwd]`).
    spellcheck_enabled: bool,
    spellcheck_fetch: Option<FetchId>,
    cwd: Option<String>,
    slash_commands: Vec<String>,
    skills: Vec<String>,
    // ---- the dispatch (U07d)
    /// The session's and the host's facts as last set ([`Self::set_facts`]).
    facts: SendFacts,
    /// ChatSurface's `clearedFromSessionId`, by the session `/clear` made:
    /// the window's `cleared:<id>` keys (U07k).
    cleared_from: ClearedFrom,
    /// The live region's text (`liveAnnouncement`).
    announcement: String,
    /// What the armed first timer will say.
    announce_next: String,
    announce_timer: Option<TimerId>,
    /// The pickers' requests, out with the entry point's effects.
    menu_out: Vec<Out>,
    // ---- voice dictation (U07c3, CC 2.1.332, CC 2.1.335)
    /// `useVoice`'s state.
    voice: Voice,
    /// `baseRef` (PromptInput.tsx:795).
    dictation: Dictation,
    pending_voice_send: Option<PendingVoiceSend>,
    held_voice_view: Option<SessionView>,
    voice_send_timer: Option<TimerId>,
    voice_hidden_timer: Option<TimerId>,
    /// The window is hidden (`document.visibilityState`).
    window_hidden: bool,
    // ---- bookkeeping ----
    /// The effect deps changed since the last commit.
    dirty: bool,
    next_id: u64,
    fetches: HashMap<FetchId, Req>,
    calls: HashMap<u64, CallThen>,
    timers: HashMap<TimerId, Timer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timer {
    Save,
    Notice,
    /// `announce`'s first timer: speak the message.
    Announce,
    /// Its second: empty the region again.
    Unannounce,
    /// CC 2.1.335: held voice Send fallback timeout.
    VoiceSendTail,
    /// CC 2.1.332: hidden window dictation stop timeout.
    VoiceHidden,
}

impl Default for Composer {
    fn default() -> Self {
        Self::new()
    }
}

fn draft_url(id: &str) -> String {
    format!("/api/sessions/{id}/prompt-draft")
}

/// `res.ok ? res.json() : null`, with a body that isn't JSON (or a failed
/// fetch) as `Err` (the promise rejects).
pub(crate) fn ok_json(outcome: &FetchOutcome) -> Result<Option<Value>, ()> {
    match outcome {
        FetchOutcome::Failed(_) => Err(()),
        FetchOutcome::Response { status, .. } => {
            if !(200..300).contains(status) {
                return Ok(None);
            }
            outcome.read_json().map(Some).map_err(|_| ())
        }
    }
}

/// A draft reply's `images` (`Array.isArray(data?.images) ? ... : []`).
pub(crate) fn draft_images(data: Option<&Value>) -> Vec<AttachedImage> {
    match data.and_then(|d| d.get("images")) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect(),
        _ => Vec::new(),
    }
}

/// The text and the pictures of a queued row (`editQueued`'s result).
pub(crate) fn lifted_row(item: &Value) -> (String, Vec<AttachedImage>) {
    let text = item.get("text").and_then(Value::as_str).unwrap_or("");
    (text.to_owned(), draft_images(Some(item)))
}

/// The highest ordinal of `images`, from `0`.
fn max_ordinal(images: &[AttachedImage]) -> f64 {
    rules::ordinal_floor_after_restore(0.0, images)
}

/// `value.lastIndexOf("\n", caret - 1) + 1`: the line start (`fromIndex`
/// clamps to 0, so a caret at 0 still sees a newline at 0).
fn line_start(value: &str, caret: usize) -> usize {
    let upto = caret.saturating_sub(1);
    value.as_bytes()[..value.len().min(upto + 1)]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1)
}

/// `value.indexOf("\n", caret)`, or the length.
fn line_end(value: &str, caret: usize) -> usize {
    let from = caret.min(value.len());
    value[from..].find('\n').map_or(value.len(), |i| from + i)
}

/// `\[Image #(\d+)\]` ordinals of `text`.
fn extract_ordinals(text: &str) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    let mut from = 0;
    while let Some(rel) = text[from..].find("[Image #") {
        let at = from + rel + "[Image #".len();
        let digits = text[at..].bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && text.as_bytes().get(at + digits) == Some(&b']') {
            let n: f64 = text[at..at + digits].parse().unwrap_or(f64::NAN);
            if !out.contains(&n) {
                out.push(n);
            }
            from = at + digits + 1;
        } else {
            from = at - "[Image #".len() + 1;
        }
    }
    out
}

/// The two partial-token cleanups of onChange (PromptInput.tsx:2156):
/// `\[Image #N[^\]]*$` (the first such start past the last `]`) and
/// `^[^\[]*Image #N\]` (the last such end before the first `[`).
fn strip_partial_token(text: &str, ord: f64) -> String {
    let n = rules::num_text(ord);
    let head = format!("[Image #{n}");
    let mut s = text.to_owned();
    let last_close = s.rfind(']').map_or(0, |i| i + 1);
    if let Some(rel) = s[last_close..].find(&head) {
        s.truncate(last_close + rel);
    } else if last_close > 0 {
        // A `]` that is part of the head itself can't exist (the head has
        // none), so an occurrence before the last `]` never matches.
    }
    let tail = format!("Image #{n}]");
    let limit = s.find('[').unwrap_or(s.len());
    let mut best = None;
    let mut from = 0;
    while let Some(rel) = s[from..].find(&tail) {
        let k = from + rel;
        if k > limit {
            break;
        }
        best = Some(k);
        from = k + 1;
    }
    if let Some(k) = best {
        s.replace_range(..k + tail.len(), "");
    }
    s
}

impl Composer {
    pub fn new() -> Self {
        Composer {
            plain: false,
            value: String::new(),
            caret: 0,
            text_rev: 0,
            images: Vec::new(),
            session_id: None,
            picker: PickerState::default(),
            paste_ranges: Vec::new(),
            pending_paste: None,
            prev_value: String::new(),
            effect_caret: None,
            hist: rules::HistoryCursor::default(),
            hist_images_stash: Vec::new(),
            hist_shown: None,
            cleared_draft: None,
            kept_drafts: Vec::new(),
            failed_send: None,
            unseeded: Vec::new(),
            send_failed: None,
            lifted: HashMap::new(),
            user_typed: false,
            seeded_for: None,
            last_seen_session: None,
            left_with: None,
            own_draft: None,
            pending_draft: None,
            save_timer: None,
            injection_applied: false,
            last_escape: NO_ESCAPE,
            focus_request: false,
            sudo_prompt: None,
            bash_running: false,
            invisible_notice: None,
            notice_timer: None,
            dismissed_hints: Vec::new(),
            ordinal_counter: 0.0,
            prompt_color: PromptColorState::default(),
            slash_menu: None,
            slash_arg_menu: None,
            at_menu: None,
            emoji_menu: None,
            at_no_rows_for: None,
            sdk_commands: None,
            models: None,
            slash_arg_ctx: slash_args::SlashArgContext::default(),
            last_view: None,
            emoji_enabled: true,
            emoji_dep: None,
            emoji_fetch: None,
            spellcheck_enabled: true,
            spellcheck_fetch: None,
            cwd: None,
            slash_commands: Vec::new(),
            skills: Vec::new(),
            facts: SendFacts::default(),
            cleared_from: ClearedFrom::default(),
            announcement: String::new(),
            announce_next: String::new(),
            announce_timer: None,
            menu_out: Vec::new(),
            voice: Voice::default(),
            dictation: Dictation::default(),
            pending_voice_send: None,
            held_voice_view: None,
            voice_send_timer: None,
            voice_hidden_timer: None,
            window_hidden: false,
            dirty: false,
            next_id: 0,
            fetches: HashMap::new(),
            calls: HashMap::new(),
            timers: HashMap::new(),
        }
    }

    // ------------------------------------------------------------ reads

    /// `disableSlash` with an `onSend` of its own (the goal editor's
    /// `PromptInput`): no slash menu, no command and no `!`; what is sent is
    /// the host's ([`Out::Submit`]).
    pub fn plain() -> Self {
        Composer {
            plain: true,
            ..Self::new()
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    /// Where the caret goes after the model's own write.
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Bumped on every write the model makes to the text (not on
    /// [`Self::edited`], which mirrors the editor).
    pub fn text_rev(&self) -> u64 {
        self.text_rev
    }

    pub fn images(&self) -> &[AttachedImage] {
        &self.images
    }

    /// Where the large pastes sit (UTF-16), as of the last commit.
    pub fn paste_ranges(&self) -> &[PasteRange] {
        &self.paste_ranges
    }

    /// Voice dictation's state (U07c3): listening, the error and the
    /// notice the mic button and the footer show.
    pub fn voice(&self) -> &Voice {
        &self.voice
    }

    /// `baseRef`: the text dictation joins onto.
    pub fn dictation_base(&self) -> &str {
        self.dictation.base()
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn picker(&self) -> &PickerState {
        &self.picker
    }

    /// `isBashMode` (PromptInput.tsx:1904).
    pub fn is_bash_mode(&self) -> bool {
        !self.plain && self.value.starts_with('!')
    }

    pub fn bash_running(&self) -> bool {
        self.bash_running
    }

    /// The command the sudo password modal is open for.
    pub fn sudo_prompt(&self) -> Option<&str> {
        self.sudo_prompt.as_deref()
    }

    /// `sendFailedNotice`: the hint, on the session it was raised in.
    pub fn send_failed_notice(&self) -> Option<&str> {
        match &self.send_failed {
            Some((sid, text)) if *sid == self.session_id => Some(text),
            _ => None,
        }
    }

    pub fn invisible_notice(&self) -> Option<&str> {
        self.invisible_notice.as_deref()
    }

    /// The footer's keyword hint and its state.
    pub fn hint(&self) -> Option<(&'static rules::KeywordHint, rules::HintState)> {
        rules::detected_hint(&self.value, &self.dismissed_hints)
    }

    /// The prompt accent for the bound session (`activePromptColor`).
    pub fn prompt_color(&self) -> Option<PromptColor> {
        self.prompt_color.active(self.session_id.as_deref())
    }

    /// The polite live region's text ("Message queued." while it speaks).
    pub fn announcement(&self) -> &str {
        &self.announcement
    }

    /// The session `/clear` left for `session_id` (`/rewind`'s target):
    /// `sessionStorage.getItem(`cleared:${id}`)`.
    pub fn cleared_from(&self, session_id: &str) -> Option<String> {
        self.cleared_from.get(session_id)
    }

    /// Keeps the `cleared:<id>` keys in `storage` (the window's
    /// `sessionStorage`) from now on, so a composer made later over the
    /// same storage reads them (U07k). Set it before the composer is used:
    /// what its own storage held stays there.
    pub fn set_session_storage(&mut self, storage: std::sync::Arc<dyn SessionStorage>) {
        self.cleared_from = ClearedFrom::with(storage);
    }

    /// The session's and the host's half of what a send reads (the view
    /// sets it from the bound session's state before each send). The
    /// composer adds its own: the SDK command list, the prompt color, the
    /// session `/clear` left.
    pub fn set_facts(&mut self, facts: SendFacts) {
        self.facts = facts;
    }

    /// What `handleSend` reads now, over `view` when the caller has one
    /// (else the facts' own status, and the init's names as observed).
    fn send_facts(&self, view: Option<&SessionView>) -> SendFacts {
        let mut f = self.facts.clone();
        f.session_id = self.session_id.clone();
        match view {
            Some(v) => {
                f.pending = v.pending;
                f.slash_commands = v.slash_commands.clone();
            }
            None => f.slash_commands = self.slash_commands.clone(),
        }
        f.sdk_commands = match (&self.sdk_commands, &self.session_id) {
            (Some((for_id, list)), Some(id)) if for_id == id => list.clone(),
            _ => None,
        };
        f.prompt_color = self.prompt_color();
        f.cleared_from = self
            .session_id
            .as_ref()
            .and_then(|id| self.cleared_from.get(id));
        f
    }

    /// `disabled={inputDisabled || bashRunning}` (PromptInput.tsx:2221).
    pub fn input_disabled(&self, view: &SessionView) -> bool {
        !view.ready || self.bash_running
    }

    /// The Send / Queue buttons' `disabled` (PromptInput.tsx:2277).
    pub fn send_button_disabled(&self, view: &SessionView) -> bool {
        !view.ready
            || view.send_disabled
            || (rules::utf16_len(claudius_agent::js::trim(&self.value)) == 0
                && self.images.is_empty())
    }

    /// `promptHistory` (ChatSurface.tsx:2108): the sent prompts with this
    /// session's lifted ones merged in, texts only.
    pub fn history(&self, view: &SessionView) -> Vec<String> {
        let lifted = self
            .session_id
            .as_ref()
            .and_then(|id| self.lifted.get(id))
            .map_or(&[][..], Vec::as_slice);
        rules::build_prompt_history(&view.sent, lifted)
    }

    /// `promptHistory` entries with their attached images (CC 2.1.348).
    pub fn history_entries(&self, view: &SessionView) -> Vec<rules::PromptHistoryEntry> {
        let lifted = self
            .session_id
            .as_ref()
            .and_then(|id| self.lifted.get(id))
            .map_or(&[][..], Vec::as_slice);
        rules::build_prompt_history_entries(&view.sent, lifted)
    }

    /// The draft under the recalled prompt the box shows, edited or not, is
    /// kept: the browsing ends.
    fn keep_browsed_draft(&mut self) {
        if self.hist.idx.is_none() {
            return;
        }
        let draft = Stash {
            text: std::mem::take(&mut self.hist.stash),
            images: std::mem::take(&mut self.hist_images_stash),
            paste_ranges: Vec::new(),
        };
        self.keep_draft(draft);
    }

    fn keep_draft(&mut self, draft: Stash) {
        if rules::should_stash_cleared_draft(&draft.text, draft.images.len()) {
            self.kept_drafts.push(draft);
        }
    }

    fn reset_history(&mut self) {
        self.hist = rules::HistoryCursor::default();
        self.hist_images_stash.clear();
        self.hist_shown = None;
    }

    /// Whether a draft PUT is waiting on the debounce.
    pub fn has_pending_draft(&self) -> bool {
        self.pending_draft.is_some()
    }

    // ------------------------------------------------------- plumbing

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn fetch(
        &mut self,
        out: &mut Vec<Out>,
        method: &'static str,
        url: String,
        body: Option<String>,
        then: Req,
    ) {
        let id = FetchId(self.id());
        let headers = if body.is_some() {
            JSON_HEADERS.to_vec()
        } else {
            Vec::new()
        };
        self.fetches.insert(id, then);
        out.push(Out::Fetch(FetchRequest {
            id,
            method,
            url,
            headers,
            body,
        }));
    }

    fn set_timer(&mut self, out: &mut Vec<Out>, kind: Timer, ms: f64) -> TimerId {
        let id = TimerId(self.id());
        self.timers.insert(id, kind);
        out.push(Out::SetTimer { id, ms });
        id
    }

    fn clear_timer(&mut self, out: &mut Vec<Out>, id: Option<TimerId>) {
        if let Some(id) = id
            && self.timers.remove(&id).is_some()
        {
            out.push(Out::ClearTimer { id });
        }
    }

    /// `setValue(next)` with the caret at `caret` (a model write).
    fn set_value(&mut self, next: String, caret: usize) {
        if next != self.value {
            self.dirty = true;
        }
        self.value = next;
        self.caret = caret.min(self.value.len());
        self.text_rev += 1;
        self.effect_caret = None;
    }

    /// The paste ranges' layout effect (PromptInput.tsx:400): runs when the
    /// value changed since it last ran.
    fn sync_paste_ranges(&mut self) {
        if self.prev_value == self.value {
            return;
        }
        let prev = std::mem::replace(&mut self.prev_value, self.value.clone());
        let pending = self.pending_paste.take();
        let caret = self
            .effect_caret
            .unwrap_or_else(|| rules::utf16_len(&self.value));
        self.paste_ranges = intake::track_paste(
            &prev,
            &self.value,
            pending.as_ref(),
            Some(caret),
            &self.paste_ranges,
        );
    }

    /// `setImages(next)`: a new array, so the save effect's deps change.
    fn set_images(&mut self, next: Vec<AttachedImage>) {
        self.images = next;
        self.dirty = true;
    }

    /// `refreshPickerState(value, caret)` (PromptInput.tsx:1257): the slash
    /// token under the caret (`slashTokenBeforeCaret`, and whether the
    /// whole input is that one `/word`), the slash-arg token (CC 2.1.335),
    /// the `@` token, and the `:emoji` token when emoji completion is on.
    pub fn refresh_picker_state(&mut self, value: &str, caret: usize) {
        let caret_b = slash::floor_boundary(value, caret);
        let before = &value[..caret_b];
        let slash_tok = mention::caret_token(value, caret_b, '/').filter(|_| !self.plain);
        let at_tok = mention::caret_token(value, caret_b, '@');
        let arg_token = if at_tok.is_none() && !self.plain {
            slash_args::slash_arg_token_before_caret(value, caret_b)
        } else {
            None
        };
        self.picker = PickerState {
            open: slash_tok.is_some(),
            slash_query: slash_tok.map(|(q, _)| q.to_owned()),
            slash_at_start: slash_tok.is_some() && slash::slash_at_start(value),
            slash_open_start: slash_tok.map(|(_, s)| s),
            at_query: at_tok.map(|(q, _)| q.to_owned()),
            at_open_start: at_tok.map(|(_, s)| s),
            emoji_query: if self.emoji_enabled {
                emoji::parse_emoji_trigger(before).map(str::to_owned)
            } else {
                None
            },
            arg_token,
        };
        self.sync_menus();
    }

    /// The textarea's `onSelect`: [`Self::caret_moved`], where a selection
    /// is off every `@` and `/` token.
    pub fn selection_moved(&mut self, sel: Selection) -> Vec<Out> {
        if sel.start == sel.end {
            return self.caret_moved(sel.start);
        }
        self.picker.at_query = None;
        self.picker.at_open_start = None;
        self.picker.open = false;
        self.picker.slash_query = None;
        self.picker.slash_open_start = None;
        self.picker.slash_at_start = false;
        self.sync_menus();
        self.commit()
    }

    /// CC 2.1.347: caret moved without editing (click, arrow keys). Open `@`
    /// and `/` menus follow only the token whose sigil sits at `open_start`,
    /// closing if the caret moved to another token or off every token.
    pub fn caret_moved(&mut self, caret: usize) -> Vec<Out> {
        let mut out = Vec::new();
        let caret_b = slash::floor_boundary(&self.value, caret);
        self.caret = caret_b;
        if self.picker.at_query.is_some() {
            let next =
                mention::follow_caret_token(&self.value, caret_b, '@', self.picker.at_open_start);
            if next.is_none() {
                self.picker.at_open_start = None;
            }
            self.picker.at_query = next;
        }
        if self.picker.open {
            let next = mention::follow_caret_token(
                &self.value,
                caret_b,
                '/',
                self.picker.slash_open_start,
            );
            if next.is_none() {
                self.picker.open = false;
                self.picker.slash_open_start = None;
                self.picker.slash_at_start = false;
            }
            self.picker.slash_query = next;
        }
        self.sync_menus();
        self.commit_into(&mut out);
        out
    }

    /// `closePickers` (PromptInput.tsx:1291).
    fn close_pickers(&mut self) {
        self.picker = PickerState::default();
        self.sync_menus();
    }

    fn delete_draft(&mut self, out: &mut Vec<Out>) {
        if let Some(id) = self.session_id.clone() {
            self.fetch(out, "DELETE", draft_url(&id), None, Req::Ignore);
        }
    }

    /// The effects whose deps changed: the debounced draft save
    /// (PromptInput.tsx:741).
    pub fn commit(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        self.commit_into(&mut out);
        out
    }

    fn commit_into(&mut self, out: &mut Vec<Out>) {
        // The layout effects run before the passive ones.
        self.sync_paste_ranges();
        // The pickers' effects (children's effects run before the parent's).
        out.append(&mut self.menu_out);
        // The render-time guard (:687): an injection before the first seed
        // counts as typed, on every render.
        if self.seeded_for.is_none() && self.injection_applied {
            self.user_typed = true;
        }
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        // The previous run's cleanup: `clearTimeout(t)`.
        let old = self.save_timer.take();
        self.clear_timer(out, old);
        let Some(id) = self.session_id.clone() else {
            return;
        };
        if self.seeded_for.as_deref() != Some(id.as_str()) {
            return;
        }
        if !self.user_typed && self.value.is_empty() && self.images.is_empty() {
            return;
        }
        // CC 2.1.348 — mid Cmd/Ctrl+↑ browse with an untouched recalled prompt,
        // persist the user's stashed draft instead of overwriting it with the
        // recalled prompt. Once edited, the edit is their work and saves as-is.
        let browsing = self.hist.idx.is_some() && self.hist_shown.as_deref() == Some(&self.value);
        let (draft_text, draft_images) = if browsing {
            (self.hist.stash.clone(), self.hist_images_stash.clone())
        } else {
            (self.value.clone(), self.images.clone())
        };
        self.pending_draft = Some(PendingDraft {
            session_id: id,
            text: draft_text,
            images: draft_images,
        });
        self.save_timer = Some(self.set_timer(out, Timer::Save, DRAFT_SAVE_MS));
    }

    /// `flushPendingDraft(ref, { unloading })` (pending-draft.ts:78).
    fn flush_pending(&mut self, out: &mut Vec<Out>, unloading: bool) {
        let req = rules::build_draft_flush_request(self.pending_draft.as_ref(), unloading);
        self.pending_draft = None;
        if let Some(r) = req {
            self.fetch(out, r.method, r.url, Some(r.body), Req::Ignore);
        }
    }

    // -------------------------------------------------- session switch

    /// The bound session changed (`sessionId` prop): the render-time reset
    /// (PromptInput.tsx:669), the effects' cleanups (the debounce's
    /// `clearTimeout`, then the pending draft's flush to the session it was
    /// recorded for, :779), then the new session's seed GET (:690) and
    /// ChatSurface's prompt-color load (:307). A no-op for the same id.
    pub fn bind(&mut self, session_id: Option<&str>) -> Vec<Out> {
        let mut out = Vec::new();
        let next = session_id.map(str::to_owned);
        if next == self.session_id && self.last_seen_session == next {
            return out;
        }
        // The render: the reset of everything tied to the old session.
        let left = std::mem::replace(&mut self.session_id, next.clone());
        self.last_seen_session = next.clone();
        let (moved, unsaved) = self.leave_box(left.as_deref(), next.as_deref());
        self.user_typed = false;
        self.reset_history();
        self.cleared_draft = None;
        // The password card belongs to the session it was opened in.
        self.sudo_prompt = None;
        // Dictation is the session's it was started in: what is said next
        // isn't for the other one's box (GF411; the TS goes on).
        if left.is_some() {
            self.drop_dictation(&mut out);
        }
        self.check_held_voice_send(&mut out);
        // The commit: the cleanups of the effects keyed on `sessionId`, in
        // declaration order (the seed's `cancelled`, the debounce's
        // `clearTimeout`, the pending draft's flush), ...
        self.fetches
            .retain(|_, r| !matches!(r, Req::Seed(_) | Req::Color(_)));
        let old = self.save_timer.take();
        self.clear_timer(&mut out, old);
        self.flush_pending(&mut out, false);
        self.save_kept_drafts(&mut out, left.clone());
        if let Some(typed) = unsaved {
            save_to_draft(&mut out, left.clone(), typed);
        }
        self.save_unseeded(&mut out, left);
        if moved {
            self.paste_ranges.clear();
            self.pending_paste = None;
            self.set_value(String::new(), 0);
            self.set_images(Vec::new());
            self.close_pickers();
            self.ordinal_counter = 0.0;
        }
        // Cancelled by the move itself (GF176): the TS, whose session is
        // unbound while a tab wakes, puts it in the draft at once.
        if let Some(f) = self.failed_send.take_if(|f| f.cancelled) {
            save_to_draft(&mut out, f.session_id, f.stash);
        }
        // ... then the new runs: the seed GET, the debounced save (which
        // the seed guard normally stops), and ChatSurface's color load.
        if let Some(id) = &next {
            self.fetch(&mut out, "GET", draft_url(id), None, Req::Seed(id.clone()));
        }
        self.dirty = true;
        self.commit_into(&mut out);
        if let Some(id) = next {
            let url = format!("/api/sessions/{id}/prompt-color");
            self.fetch(&mut out, "GET", url, None, Req::Color(id));
        }
        // `useSdkCommands(sessionId)` (fired first in the TS: the three are
        // concurrent GETs), and the `@` picker's agent list if it is open.
        self.load_sdk_commands(&mut out);
        self.sync_menus();
        out.append(&mut self.menu_out);
        out
    }

    /// What [`Self::bind`] does with the box on the way from `left` to
    /// `next`: whether it empties, as what it holds is another chat's draft
    /// (GF420), and what was
    /// written there before `left`'s own draft landed, which no save has yet.
    ///
    /// Text written while no chat was bound is for the next one.
    fn leave_box(&mut self, left: Option<&str>, next: Option<&str>) -> (bool, Option<Stash>) {
        let own = self.own_draft.take();
        let before = self.left_with.take();
        let Some(left) = left else {
            let Some((chat, text, images)) = before else {
                return (false, None);
            };
            let same = text == self.value && images == self.images.len();
            if next == Some(chat.as_str()) {
                self.own_draft = same.then_some(text);
                return (false, None);
            }
            return (same, None);
        };
        let browsing = self.hist.idx.is_some() && self.hist_shown.as_deref() == Some(&self.value);
        let (text, images) = if browsing {
            (self.hist.stash.clone(), self.hist_images_stash.clone())
        } else {
            (self.value.clone(), self.images.clone())
        };
        let unseeded = self.seeded_for.as_deref() != Some(left);
        let unsaved = (unseeded && own.as_ref() != Some(&text)).then_some(Stash {
            text,
            images,
            paste_ranges: Vec::new(),
        });
        if next.is_none() {
            self.left_with = Some((left.to_owned(), self.value.clone(), self.images.len()));
        }
        (next.is_some(), unsaved)
    }

    /// The composer goes away (the effects' unmount cleanups); `unloading`
    /// is the page's `pagehide` (the PUT asks for `keepalive`).
    pub fn unmount(&mut self, unloading: bool) -> Vec<Out> {
        let mut out = Vec::new();
        let old = self.save_timer.take();
        self.clear_timer(&mut out, old);
        self.flush_pending(&mut out, unloading);
        // What wasn't delivered would go with the box: into its session's
        // draft, after what the flush saved.
        let bound = self.session_id.clone();
        self.save_kept_drafts(&mut out, bound.clone());
        self.save_unseeded(&mut out, bound);
        if let Some(f) = self.failed_send.take() {
            save_to_draft(&mut out, f.session_id, f.stash);
        }
        let notice = self.notice_timer.take();
        self.clear_timer(&mut out, notice);
        // `useVoice`'s unmount cleanup (useVoice.ts:497).
        self.unmount_voice(&mut out);
        out
    }

    /// PromptInput unmounting and mounting again (U07n): ChatSurface's page
    /// (`app/[workspaceId]/page.tsx`) gave way to another route or another
    /// workspace's page. The unmount's cleanups first
    /// ([`Self::unmount`]: the debounce cleared, the pending draft flushed
    /// to its session); then everything is as a fresh mount has it, the
    /// state of ChatSurface the composer holds too (it unmounts with the
    /// page): no session bound (the next [`Self::bind`] seeds its draft
    /// and loads its color), an empty box with no images or paste ranges,
    /// the pickers closed (the SDK commands, the agents and the emoji
    /// setting load again), the history cursor, the stashed, cleared and
    /// failed drafts and the failure hint gone, the lifted history, the
    /// sudo step, a running `!` command's lock, the hidden-characters
    /// notice, the dismissed hints, the image ordinals, the Escape clock,
    /// a queued focus, the announcement, the prompt colors, the send
    /// facts.
    ///
    /// Kept: the `cleared:<id>` keys (the window's `sessionStorage`
    /// outlives the page), the messages still on their way (one that comes
    /// back undelivered goes to its session's draft, GF177), a Clear whose
    /// new session is on its way (it remembers the old one), and the
    /// request ids, so a reply to any other request the old mount made
    /// finds nothing here (a React state setter on an unmounted component
    /// does nothing). [`Self::text_rev`] moves on, so
    /// the editor takes the empty text.
    pub fn remount(&mut self) -> Vec<Out> {
        let out = self.unmount(false);
        let calls = std::mem::take(&mut self.calls)
            .into_iter()
            .filter_map(|(token, then)| match then {
                CallThen::Send { .. } | CallThen::Lift { .. } => Some((token, then)),
                // Its message goes out, or into the draft, when it is told.
                CallThen::Goal {
                    then: Then::PlanSend { .. },
                    ..
                } => Some((token, then)),
                CallThen::Goal { delivered, .. } => delivered.map(|d| (token, *d)),
                // The page writes `cleared:<new>` whatever it draws by then.
                CallThen::Native(Then::Cleared { .. }) => Some((token, then)),
                CallThen::Pick | CallThen::Native(_) => None,
            })
            .collect();
        let fresh = Composer {
            calls,
            text_rev: self.text_rev + 1,
            next_id: self.next_id,
            cleared_from: self.cleared_from.clone(),
            ..Composer::new()
        };
        *self = fresh;
        out
    }

    /// `/color`'s optimistic set for the bound session.
    pub fn set_prompt_color(&mut self, color: Option<PromptColor>) {
        if let Some(id) = &self.session_id {
            self.prompt_color.set(id, color);
        }
    }

    // ------------------------------------------------------------ edits

    /// The editor's text changed (`onChange`, PromptInput.tsx:2539): typing,
    /// a paste, cut, undo, an IME preedit. `caret` is the editor's after the
    /// change (`selectionStart`); `composing` is `composingRef`: the edit is
    /// a composition's, its commit or cancel included (U22g1).
    pub fn edited(&mut self, next: &str, caret: usize, composing: bool) -> Vec<Out> {
        let mut out = Vec::new();
        self.user_typed = true;
        self.send_failed = None;
        // CC 2.1.332: editing while dictating stops dictation and explains why.
        if next != self.value {
            self.stop_dictation_on_edit(&mut out);
        }
        // CC 2.1.332: history browsing survives edits (do not reset `self.hist`).
        if !composing {
            let before = extract_ordinals(&self.value);
            let after = extract_ordinals(next);
            let dropped: Vec<f64> = before.into_iter().filter(|o| !after.contains(o)).collect();
            if !dropped.is_empty() {
                let kept = self
                    .images
                    .iter()
                    .filter(|im| !dropped.contains(&im.ordinal))
                    .cloned()
                    .collect();
                self.set_images(kept);
                let mut cleaned = next.to_owned();
                for ord in &dropped {
                    cleaned = strip_partial_token(&cleaned, *ord);
                }
                let len = cleaned.len();
                self.set_value(cleaned.clone(), len);
                self.refresh_picker_state(&cleaned, len);
                self.commit_into(&mut out);
                return out;
            }
            // `* ` at a line start becomes `• ` (PromptInput.tsx:2170).
            let grew_by_one = rules::utf16_len(next) == rules::utf16_len(&self.value) + 1;
            if grew_by_one && caret > 0 && next.as_bytes().get(caret - 1) == Some(&b' ') {
                let ls = line_start(next, caret);
                let before_caret = &next[ls.min(caret)..caret];
                let ws = before_caret
                    .char_indices()
                    .find(|(_, c)| !rules::is_js_space(*c))
                    .map_or(before_caret.len(), |(i, _)| i);
                if &before_caret[ws..] == "* " {
                    let indent = &before_caret[..ws];
                    let replaced = format!(
                        "{}{indent}{} {}",
                        &next[..ls],
                        rules::BULLET_GLYPH,
                        &next[caret..]
                    );
                    // `•` is wider than `*` in bytes; the caret stays after it.
                    let at = ls + indent.len() + rules::BULLET_GLYPH.len_utf8() + 1;
                    self.set_value(replaced.clone(), at);
                    self.refresh_picker_state(&replaced, at);
                    self.commit_into(&mut out);
                    return out;
                }
            }
            // Typing the closing `:` of a known `:name:` swaps it for the
            // emoji (:2197).
            if self.emoji_enabled
                && let Some((replaced, at)) = emoji::complete_on_close(&self.value, next, caret)
            {
                self.set_value(replaced.clone(), at);
                self.refresh_picker_state(&replaced, at);
                self.commit_into(&mut out);
                return out;
            }
        }
        if next != self.value {
            self.dirty = true;
        }
        self.value = next.to_owned();
        self.caret = caret.min(self.value.len());
        self.effect_caret = Some(intake::utf16_offset(next, caret));
        self.refresh_picker_state(next, caret);
        self.commit_into(&mut out);
        out
    }

    /// `applyEdit(start, end, insert, caretOffset)` (PromptInput.tsx:1324).
    fn apply_edit(&mut self, start: usize, end: usize, insert: &str, caret_offset: usize) {
        let next = format!("{}{insert}{}", &self.value[..start], &self.value[end..]);
        self.user_typed = true;
        let at = start + caret_offset;
        self.set_value(next.clone(), at);
        self.refresh_picker_state(&next, at);
    }

    /// `clearInput` (PromptInput.tsx:991): Ctrl+C when idle, double Esc.
    fn clear_input(&mut self, out: &mut Vec<Out>) {
        // CC 2.1.335: no held Send and no late transcript refills the box.
        self.drop_dictation(out);
        self.sync_paste_ranges();
        // A recalled prompt is in the history: the draft under it is what ↑
        // brings back.
        let recalled = self.hist.idx.is_some() && self.hist_shown.as_deref() == Some(&self.value);
        let kept = self.kept_drafts.len();
        self.keep_browsed_draft();
        if recalled && self.kept_drafts.len() > kept {
            self.pending_draft = None;
            self.delete_draft(out);
            self.user_typed = true;
        } else if rules::should_stash_cleared_draft(&self.value, self.images.len()) {
            self.cleared_draft = Some(Stash {
                text: self.value.clone(),
                images: self.images.clone(),
                paste_ranges: self.paste_ranges.clone(),
            });
            self.pending_draft = None;
            self.delete_draft(out);
            self.user_typed = true;
        }
        self.paste_ranges.clear();
        self.pending_paste = None;
        self.set_value(String::new(), 0);
        self.set_images(Vec::new());
        self.close_pickers();
        self.ordinal_counter = 0.0;
        self.reset_history();
    }

    /// `applyRecalledText` (PromptInput.tsx:1349).
    fn apply_recalled(&mut self, text: String, recalled: bool) {
        let len = text.len();
        self.set_value(text.clone(), len);
        if recalled {
            self.close_pickers();
        } else {
            self.refresh_picker_state(&text, len);
        }
    }

    /// `recallHistory(dir)` (PromptInput.tsx:1710, CC 2.1.332, CC 2.1.348):
    /// steps through history entries (preserving unsent draft + images in
    /// stash, and per-entry edits in `hist.edits`).
    fn recall_history(&mut self, up: bool, entries: &[rules::PromptHistoryEntry]) -> bool {
        let texts: Vec<String> = entries.iter().map(|e| e.text.clone()).collect();
        let entering = self.hist.idx.is_none();
        let dir = if up { -1 } else { 1 };
        match rules::step_prompt_history(&texts, &self.hist, &self.value, dir) {
            rules::HistoryStep::Pass => false,
            rules::HistoryStep::Stay { cursor } => {
                self.hist = cursor;
                true
            }
            rules::HistoryStep::Show {
                cursor,
                text,
                draft,
            } => {
                if entering && !draft {
                    self.hist_images_stash = self.images.clone();
                }
                let shown_images = if draft {
                    std::mem::take(&mut self.hist_images_stash)
                } else {
                    let entry_images = cursor
                        .idx
                        .and_then(|i| entries.get(i))
                        .map_or(&[][..], |e| e.images.as_slice());
                    entry_images
                        .iter()
                        .filter(|im| {
                            text.contains(&format!("[Image #{}]", rules::num_text(im.ordinal)))
                        })
                        .cloned()
                        .collect()
                };
                self.hist_shown = if !draft
                    && cursor
                        .idx
                        .and_then(|i| entries.get(i))
                        .is_some_and(|e| e.text == text)
                {
                    Some(text.clone())
                } else {
                    None
                };
                self.hist = cursor;
                self.ordinal_counter =
                    rules::ordinal_floor_after_restore(self.ordinal_counter, &shown_images);
                self.set_images(shown_images);
                self.apply_recalled(text, !draft);
                true
            }
        }
    }

    fn failed_send_here(&self) -> Option<&FailedSend> {
        self.failed_send
            .as_ref()
            .filter(|f| f.session_id == self.session_id)
    }

    // ------------------------------------------------------------- keys

    /// A key while the box doesn't have focus (U07h): only the open
    /// picker's `keydown` listener hears it, on the window in the capture
    /// phase (SlashCommandPicker.tsx:217, AtMentionPicker.tsx:182,
    /// EmojiShortcodePicker.tsx:66), wherever the focus is. `Some` when
    /// it took the key (`stopPropagation()`: no other listener and not the
    /// focused element sees it); the picks insert at the box's caret
    /// (`el.selectionStart` survives the blur) and focus the box.
    pub fn picker_key(&mut self, k: &Key, sel: Selection) -> Option<KeyOutcome> {
        self.menu_key(k, sel)
    }

    /// Whether a handler asked for the box's focus since the last call
    /// (its `requestAnimationFrame(() => taRef.current?.focus())`: a send
    /// :1160, the hidden-characters hold :1076, a failed send put back
    /// :1242, an injection :615, a picker's insert :1602 / :1628 /
    /// :1648). The view focuses the box on its next frame.
    pub fn take_focus_request(&mut self) -> bool {
        std::mem::take(&mut self.focus_request)
    }

    /// `onKeyDown` (PromptInput.tsx:1406). `sel` is the editor's selection,
    /// `now_ms` the clock (`performance.now()`), `composing` an IME
    /// composition in progress.
    pub fn key(
        &mut self,
        k: &Key,
        sel: Selection,
        view: &SessionView,
        now_ms: f64,
        composing: bool,
    ) -> KeyOutcome {
        let mut o = KeyOutcome::default();
        if composing {
            return o;
        }
        // An open picker's listener runs first (window, capture phase).
        if let Some(taken) = self.menu_key(k, sel) {
            return taken;
        }
        // Ctrl+C (:1414): interrupt a running turn, else clear the box.
        if k.ctrl && rules::is_letter_key(&k.key, &k.code, k.alt, 'c') && sel.start == sel.end {
            o.handled = true;
            if view.pending {
                o.out.push(Out::Call {
                    token: None,
                    call: SessionCall::Interrupt,
                });
            } else {
                self.clear_input(&mut o.out);
            }
            self.commit_into(&mut o.out);
            return o;
        }
        // Ctrl+Enter (:1436): every queued message, now.
        if k.ctrl && k.key == "Enter" {
            o.handled = true;
            if !k.repeat {
                o.out.push(Out::Call {
                    token: None,
                    call: SessionCall::SendAllQueuedNow,
                });
            }
            return o;
        }
        // Double Escape (:1446); clearing the box drops a held Send too.
        if k.key == "Escape" {
            let gap = now_ms - self.last_escape;
            self.last_escape = now_ms;
            if gap < DOUBLE_ESCAPE_MS {
                o.handled = true;
                self.clear_input(&mut o.out);
                // `lastEscapeRef.current = 0` (:1454): a third press needs
                // another pair.
                self.last_escape = NO_ESCAPE;
                self.commit_into(&mut o.out);
            }
            return o;
        }
        // Cmd/Ctrl + ↑ / ↓ (:1465, CC 2.1.331): shell-style history (not when
        // Shift is held or a selection is active).
        if rules::is_history_recall_key(&k.key, k.meta, k.ctrl, k.shift, sel.start != sel.end) {
            let entries = self.history_entries(view);
            o.handled = self.recall_history(k.key == "ArrowUp", &entries);
            self.commit_into(&mut o.out);
            return o;
        }
        // A recalled prompt deleted by hand: what was under it (GF756).
        if k.key == "ArrowUp"
            && !(k.meta || k.ctrl || k.alt || k.shift)
            && self.value.is_empty()
            && self.images.is_empty()
            && self.hist.idx.is_some()
            && rules::should_stash_cleared_draft(&self.hist.stash, self.hist_images_stash.len())
        {
            self.keep_browsed_draft();
            self.reset_history();
        }
        // Plain ↑ on an empty box restores a cleared draft (:1474).
        if k.key == "ArrowUp"
            && !k.meta
            && !k.ctrl
            && !k.alt
            && !k.shift
            && rules::can_restore_cleared_draft(&rules::RestoreGate {
                value: &self.value,
                image_count: self.images.len(),
                picker_open: self.picker.open,
                at_active: self.picker.at_query.is_some(),
                emoji_active: self.picker.emoji_query.is_some(),
                browsing_history: self.hist.idx.is_some(),
                has_stash: self.failed_send_here().is_some()
                    || self.cleared_draft.is_some()
                    || !self.kept_drafts.is_empty(),
            })
        {
            o.handled = true;
            let d = if self.failed_send_here().is_some() {
                let f = self.failed_send.take().expect("checked");
                self.user_typed = true;
                self.send_failed = None;
                f.stash
            } else {
                let cleared = self.cleared_draft.take();
                cleared
                    .or_else(|| self.kept_drafts.pop())
                    .expect("has_stash")
            };
            // The paste ranges come back too; syncing the effect's previous
            // value makes it see no edit and keep them.
            self.pending_paste = None;
            self.paste_ranges = d.paste_ranges;
            self.prev_value = d.text.clone();
            self.ordinal_counter =
                rules::ordinal_floor_after_restore(self.ordinal_counter, &d.images);
            let len = d.text.len();
            self.set_value(d.text, len);
            self.set_images(d.images);
            self.commit_into(&mut o.out);
            return o;
        }
        let at_blocks = mention::at_token_blocks_enter(
            self.picker.at_query.as_deref(),
            self.at_no_rows_for.as_deref(),
        );
        // An emoji token no emoji matches (`see :zzz`) draws no menu, so it
        // doesn't keep Enter; Tab still steps aside for it.
        let emoji_blocks = (self.picker.emoji_query.as_deref())
            .is_some_and(|q| !emoji::filter_emoji_shortcodes(q).is_empty());
        // CC 2.1.336: a typed `/mcp__server__prompt` goes to the server, in
        // its menu or not.
        let slash_blocks = self.picker.open
            && self.picker.slash_at_start
            && !crate::dispatch::helpers::is_mcp_prompt_head(
                self.picker.slash_query.as_deref().unwrap_or_default(),
            );
        // Enter (:1529): list continuation, else send (or the first queued
        // message, on an empty box).
        if k.key == "Enter" && !slash_blocks && !at_blocks && !emoji_blocks {
            o.handled = self.apply_enter(sel.start, k.shift, k.repeat, view, &mut o.out);
            return o;
        }
        // Shift+Tab on an empty box is the page's: ChatSurface's window
        // `keydown` (:1201) cycles the permission mode and its
        // `preventDefault` keeps the focus where it is (the box's own Tab
        // branch would move it back); that handler only steps aside for a
        // box with text.
        if k.key == "Tab" && k.shift && !k.meta && !k.ctrl && !k.alt && self.value.is_empty() {
            return o;
        }
        // Tab (:1567): indent / outdent a list item.
        if k.key == "Tab" && !self.picker.open && !at_blocks && self.picker.emoji_query.is_none() {
            let caret = sel.start.min(self.value.len());
            let ls = line_start(&self.value, caret);
            let le = line_end(&self.value, caret);
            let line = self.value.get(ls..le.max(ls)).unwrap_or("").to_owned();
            if !rules::is_list_line(&line) {
                o.handled = true;
                o.move_focus = Some(!k.shift);
                return o;
            }
            o.handled = true;
            if k.shift {
                let removed = line.bytes().take(2).take_while(|&b| b == b' ').count();
                if removed == 0 {
                    return o;
                }
                let at = caret.saturating_sub(ls).saturating_sub(removed);
                self.apply_edit(ls, le, &line[removed..], at);
            } else {
                self.apply_edit(ls, ls, "  ", 2 + (caret - ls));
            }
            self.commit_into(&mut o.out);
            return o;
        }
        // What the browser does with a key every rule above left alone (a
        // picker is open, so Enter and Tab stepped aside): Enter breaks the
        // line (Shift+Enter is the editor's own), Tab moves focus.
        if k.key == "Enter" && !k.shift && !k.meta {
            o.handled = true;
            o.out = self.type_newline(sel);
        } else if k.key == "Tab" {
            o.handled = true;
            o.move_focus = Some(!k.shift);
        }
        o
    }

    /// `applyEnter(caret, key)` (PromptInput.tsx:1311): Enter past every
    /// menu, or the one held for the `@` search. Continues a list (Shift
    /// and a held key too); else a held Enter does nothing (CC 2.1.330), an
    /// empty box sends the first queued message and any other its text.
    /// Whether it took the key.
    pub(super) fn apply_enter(
        &mut self,
        caret: usize,
        shift: bool,
        repeat: bool,
        view: &SessionView,
        out: &mut Vec<Out>,
    ) -> bool {
        let caret = slash::floor_boundary(&self.value, caret);
        let ls = line_start(&self.value, caret);
        let le = line_end(&self.value, caret);
        let line = self.value.get(ls..le.max(ls)).unwrap_or("").to_owned();
        if let Some(cont) = rules::compute_list_continuation(&line) {
            match cont {
                rules::ListContinuation::Empty => self.apply_edit(ls, le, "", 0),
                rules::ListContinuation::Next(next) => {
                    let insert = format!("\n{next}");
                    let n = insert.len();
                    self.apply_edit(caret, caret, &insert, n);
                }
            }
            self.commit_into(out);
            return true;
        }
        if shift {
            return false;
        }
        if repeat {
            return true;
        }
        if claudius_agent::js::trim(&self.value).is_empty()
            && self.images.is_empty()
            && let Some(first) = view.queue.first()
        {
            out.push(Out::Call {
                token: None,
                call: SessionCall::SendQueuedNow {
                    qid: first.id.clone(),
                },
            });
            return true;
        }
        let mut sent = self.submit(view);
        out.append(&mut sent);
        true
    }

    /// The textarea's own newline: the selection becomes `\n` and the edit
    /// runs as typed (`onChange`), then lands in the editor.
    fn type_newline(&mut self, sel: Selection) -> Vec<Out> {
        let end = slash::floor_boundary(&self.value, sel.end);
        let start = slash::floor_boundary(&self.value, sel.start.min(end));
        let next = format!("{}\n{}", &self.value[..start], &self.value[end..]);
        let out = self.edited(&next, start + 1, false);
        self.text_rev += 1;
        out
    }

    // ------------------------------------------------------------ send

    /// `submit()` (PromptInput.tsx:1344, CC 2.1.335): Enter, the Send / Queue
    /// button. While dictating, holds the send until the final transcript
    /// arrives (or the fallback timer fires) — checked after bounces so a
    /// bounced send keeps dictating.
    pub fn submit(&mut self, view: &SessionView) -> Vec<Out> {
        self.submit_inner(view, true)
    }

    pub(super) fn submit_now(&mut self, view: &SessionView) -> Vec<Out> {
        self.submit_inner(view, false)
    }

    fn submit_inner(&mut self, view: &SessionView, allow_defer: bool) -> Vec<Out> {
        let mut out = Vec::new();
        if view.send_disabled {
            return out;
        }
        let voice_action = if allow_defer {
            voice::voice_send_action(self.voice.listening(), self.pending_voice_send.as_ref())
        } else {
            voice::VoiceSendAction::Send
        };
        if voice_action == voice::VoiceSendAction::Ignore {
            return out;
        }
        // The dictation self-stop notice is about the draft being sent now.
        self.voice.dismiss_notice();
        if self.is_bash_mode() {
            if voice_action == voice::VoiceSendAction::Defer {
                self.hold_send_for_dictation(view, &mut out);
            } else {
                self.submit_bash(&mut out);
                self.commit_into(&mut out);
            }
            return out;
        }
        let strip = rules::strip_invisible_unicode(&self.value);
        if strip.removed_count > 0
            && rules::invisible_strip_needs_review(
                &strip.cleaned,
                strip.bidi_count,
                !self.images.is_empty(),
            )
        {
            let len = strip.cleaned.len();
            self.set_value(strip.cleaned, len);
            out.push(Out::Notice(rules::hidden_chars_notice(
                strip.removed_count,
                true,
                true,
            )));
            // :1076.
            self.focus_request = true;
            self.commit_into(&mut out);
            return out;
        }
        if claudius_agent::js::trim(&strip.cleaned).is_empty() && self.images.is_empty() {
            return out;
        }
        if voice_action == voice::VoiceSendAction::Defer {
            self.hold_send_for_dictation(view, &mut out);
            return out;
        }
        // :1407, CC 2.1.347 / CC 2.1.348: the first line keeps its indent.
        let wire = intake::send_wire(&strip.cleaned);
        if self.plain {
            out.push(Out::Submit {
                text: wire,
                images: self.images.clone(),
            });
            self.clear_input(&mut out);
            self.cleared_draft = None;
            self.commit_into(&mut out);
            return out;
        }
        let facts = self.send_facts(Some(view));
        // Before anything is let go: a mistyped command is still the user's
        // text, with its draft, its question and its dictation (GF1076).
        let head = dispatch::command_head(&wire, !self.images.is_empty(), &facts);
        if let dispatch::CommandHead::Unknown(why) = head {
            out.push(Out::Notice(why));
            self.focus_request = true;
            self.commit_into(&mut out);
            return out;
        }
        // CC 2.1.280 / 2.1.292 / 2.1.316: the large pastes still in the
        // outgoing text, as merged spans over the cleaned text.
        self.sync_paste_ranges();
        let (sent_ranges, inline_pastes) = intake::send_inline_pastes(
            &self.paste_ranges,
            &self.value,
            &strip.cleaned,
            strip.removed_count,
            &wire,
        );
        let sent = Stash {
            text: strip.cleaned.clone(),
            images: self.images.clone(),
            paste_ranges: sent_ranges,
        };
        self.paste_ranges.clear();
        self.pending_paste = None;
        self.send_failed = None;
        // `onSend(wire, images, inlinePastes)`: ChatSurface's `handleSend`
        // (U07d).
        let wire = match head {
            dispatch::CommandHead::Named(text) => text,
            _ => wire,
        };
        let actions = dispatch::handle_send_with_pastes(
            &wire,
            !self.images.is_empty(),
            false,
            inline_pastes,
            &facts,
        );
        let then = CallThen::Send {
            session_id: self.session_id.clone(),
            sent,
        };
        self.run_actions(&mut out, actions, Some(then));
        if strip.removed_count > 0 {
            self.note_invisible(&mut out, strip.removed_count, true);
        }
        // :1136.
        self.stop_dictation_for_send(&mut out);
        self.set_value(String::new(), 0);
        self.dismissed_hints.clear();
        self.set_images(Vec::new());
        self.close_pickers();
        self.ordinal_counter = 0.0;
        self.keep_browsed_draft();
        self.reset_history();
        self.user_typed = false;
        self.pending_draft = None;
        self.delete_draft(&mut out);
        // :1160.
        self.focus_request = true;
        self.commit_into(&mut out);
        out
    }

    /// `noteInvisibleStrip` (PromptInput.tsx:1311).
    fn note_invisible(&mut self, out: &mut Vec<Out>, removed: usize, from_prompt: bool) {
        if removed == 0 {
            return;
        }
        let old = self.notice_timer.take();
        self.clear_timer(out, old);
        self.invisible_notice = Some(rules::hidden_chars_notice(removed, from_prompt, false));
        self.notice_timer = Some(self.set_timer(out, Timer::Notice, NOTICE_MS));
    }

    /// `submitBash` (PromptInput.tsx:918).
    fn submit_bash(&mut self, out: &mut Vec<Out>) {
        if self.session_id.is_none() {
            return;
        }
        let stripped = &self.value[1..];
        let strip = rules::strip_invisible_unicode(stripped);
        if strip.removed_count > 0 {
            self.note_invisible(out, strip.removed_count, false);
        }
        let cmd = claudius_agent::js::trim(&strip.cleaned).to_owned();
        if cmd.is_empty() {
            return;
        }
        if rules::command_needs_sudo(&cmd) {
            // The command is committed to the password card: dictation
            // must not keep appending behind it (:930).
            self.stop_dictation_for_send(out);
            self.sudo_prompt = Some(cmd);
            return;
        }
        self.run_bash(out, cmd, None);
    }

    /// `runBashCommand(command, sudoPassword)` (PromptInput.tsx:939).
    fn run_bash(&mut self, out: &mut Vec<Out>, command: String, sudo_password: Option<String>) {
        let Some(id) = self.session_id.clone() else {
            return;
        };
        self.bash_running = true;
        self.sync_paste_ranges();
        let sent = Stash {
            text: self.value.clone(),
            images: self.images.clone(),
            paste_ranges: std::mem::take(&mut self.paste_ranges),
        };
        self.send_failed = None;
        // :946.
        self.stop_dictation_for_send(out);
        self.set_value(String::new(), 0);
        self.dismissed_hints.clear();
        self.set_images(Vec::new());
        self.close_pickers();
        self.ordinal_counter = 0.0;
        self.keep_browsed_draft();
        self.reset_history();
        self.user_typed = false;
        self.pending_draft = None;
        self.delete_draft(out);
        let mut body = serde_json::Map::new();
        body.insert("command".into(), json!(command));
        if let Some(p) = sudo_password {
            body.insert("sudoPassword".into(), json!(p));
        }
        let url = format!("/api/sessions/{}/bash", encode_uri_component(&id));
        self.fetch(
            out,
            "POST",
            url,
            Some(Value::Object(body).to_string()),
            Req::Bash(Some(id), sent),
        );
    }

    /// The sudo modal's Run: the password goes with this one request and
    /// nowhere else.
    pub fn sudo_submit(&mut self, password: &str) -> Vec<Out> {
        let mut out = Vec::new();
        if password.is_empty() {
            return out;
        }
        let Some(cmd) = self.sudo_prompt.take() else {
            return out;
        };
        self.run_bash(&mut out, cmd, Some(password.to_owned()));
        self.commit_into(&mut out);
        out
    }

    /// The sudo modal's Cancel / Esc / click outside: the command stays in
    /// the box.
    pub fn sudo_cancel(&mut self) {
        self.sudo_prompt = None;
    }

    /// `restoreUndelivered` (PromptInput.tsx:1178).
    fn restore_undelivered(
        &mut self,
        out: &mut Vec<Out>,
        origin: Option<String>,
        sent: Stash,
        error: &str,
    ) {
        let placement = rules::place_failed_send(
            origin.as_deref(),
            self.session_id.as_deref(),
            &self.value,
            self.images.len(),
        );
        match placement {
            FailedSendPlacement::SaveToOrigin => save_to_draft(out, origin, sent),
            // Its draft is still on its way: a box filled now would drop it.
            _ if self.session_id.is_some() && self.seeded_for != self.session_id => {
                self.unseeded.push((sent, error.to_owned()));
            }
            FailedSendPlacement::Stash => {
                let mut cancelled = error == "no session";
                let stash = match self.failed_send.take() {
                    // The box holds one: a second goes after the first.
                    Some(f) if f.session_id == origin => {
                        cancelled |= f.cancelled;
                        let (text, images) = rules::merge_into_draft(
                            &f.stash.text,
                            &f.stash.images,
                            &sent.text,
                            &sent.images,
                        );
                        Stash {
                            text,
                            images,
                            ..f.stash
                        }
                    }
                    other => {
                        if let Some(f) = other {
                            save_to_draft(out, f.session_id, f.stash);
                        }
                        sent
                    }
                };
                self.failed_send = Some(FailedSend {
                    session_id: origin,
                    stash,
                    cancelled,
                });
                self.send_failed = Some((
                    self.session_id.clone(),
                    rules::send_failed_notice(error, NoticePlacement::Stash).to_owned(),
                ));
            }
            FailedSendPlacement::Restore => {
                self.user_typed = true;
                // The paste ranges come back with the text (the effect's
                // previous value synced first, so it sees no edit).
                self.pending_paste = None;
                self.paste_ranges = sent.paste_ranges;
                self.prev_value = sent.text.clone();
                // A dictation started after the send seeded its base from
                // the emptied box: the next transcript appends to the
                // restored message (:1230).
                self.dictation.seed(&sent.text);
                let len = sent.text.len();
                self.set_value(sent.text, len);
                self.close_pickers();
                if !sent.images.is_empty() {
                    self.ordinal_counter = js_max(self.ordinal_counter, max_ordinal(&sent.images));
                }
                self.set_images(sent.images);
                self.send_failed = Some((
                    self.session_id.clone(),
                    rules::send_failed_notice(error, NoticePlacement::Restore).to_owned(),
                ));
                // :1242 (the caret is already at the end).
                self.focus_request = true;
            }
        }
    }

    /// A `!` command that didn't reach its session, or that it refused, goes
    /// back to the box with its pictures (GF757; the TS drops it). It isn't
    /// run again by itself: one whose answer was lost may have run.
    fn bash_undelivered(
        &mut self,
        out: &mut Vec<Out>,
        origin: Option<String>,
        sent: Stash,
        outcome: &FetchOutcome,
    ) {
        let (error, notice) = match outcome {
            FetchOutcome::Response { status, .. } if (200..300).contains(status) => return,
            FetchOutcome::Response { status, .. } if (400..500).contains(status) => {
                ("refused", rules::BASH_REFUSED)
            }
            // A server error may come after it started.
            _ => ("network", rules::BASH_LOST),
        };
        self.restore_undelivered(out, origin, sent, error);
        if let Some((_, said)) = &mut self.send_failed {
            *said = notice.to_owned();
        }
        self.commit_into(out);
    }

    fn save_kept_drafts(&mut self, out: &mut Vec<Out>, session: Option<String>) {
        for kept in std::mem::take(&mut self.kept_drafts) {
            save_to_draft(out, session.clone(), kept);
        }
    }

    /// The undelivered messages that wait for `session`'s draft go into the
    /// saved one: the box leaves it.
    fn save_unseeded(&mut self, out: &mut Vec<Out>, session: Option<String>) {
        for (sent, _) in std::mem::take(&mut self.unseeded) {
            save_to_draft(out, session.clone(), sent);
        }
    }

    /// The bound session's draft landed: the undelivered messages that
    /// waited for it join it in the box, or are stashed if the user `typed`
    /// there first.
    fn seed_landed(&mut self, out: &mut Vec<Out>, typed: bool) {
        for (sent, error) in std::mem::take(&mut self.unseeded) {
            if typed || (self.value.is_empty() && self.images.is_empty()) {
                let bound = self.session_id.clone();
                self.restore_undelivered(out, bound, sent, &error);
                continue;
            }
            let (text, images) =
                rules::merge_into_draft(&self.value, &self.images, &sent.text, &sent.images);
            self.user_typed = true;
            self.dictation.seed(&text);
            let len = text.len();
            self.set_value(text, len);
            self.close_pickers();
            self.ordinal_counter = js_max(self.ordinal_counter, max_ordinal(&images));
            self.set_images(images);
            self.send_failed = Some((
                self.session_id.clone(),
                rules::send_failed_notice(&error, NoticePlacement::Restore).to_owned(),
            ));
            self.focus_request = true;
        }
    }

    // ------------------------------------------------- around the box

    /// The Stop button (`onInterrupt`).
    pub fn interrupt(&mut self) -> Vec<Out> {
        vec![Out::Call {
            token: None,
            call: SessionCall::Interrupt,
        }]
    }

    /// A suggestion chip (ChatSurface.tsx:2856): `handleSend(s, undefined,
    /// { fromSuggestion: true })`; the box is untouched.
    pub fn pick_suggestion(&mut self, s: &str) -> Vec<Out> {
        let mut out = Vec::new();
        let facts = self.send_facts(None);
        let actions = dispatch::handle_send(s, false, true, &facts);
        // The box's images stay in the box (GF342).
        self.run_actions_with(&mut out, actions, Some(CallThen::Pick), Some(Vec::new()));
        self.commit_into(&mut out);
        out
    }

    /// `handleSend(text)` from the page, not the box (the status line's
    /// Compact: `startCompaction`'s `handleSend("/compact")`,
    /// ChatSurface.tsx:2158): the same dispatch as a typed send; the box
    /// is untouched and nothing waits on the send.
    pub fn send_from_page(&mut self, text: &str) -> Vec<Out> {
        let mut out = Vec::new();
        let facts = self.send_facts(None);
        let actions = dispatch::handle_send(text, false, false, &facts);
        self.run_actions_with(&mut out, actions, None, Some(Vec::new()));
        self.commit_into(&mut out);
        out
    }

    /// [`Self::send_from_page`] of a message the user wrote elsewhere (a
    /// reopened question's answers): one that isn't sent comes back like a
    /// typed one.
    pub fn send_prompt(&mut self, text: &str) -> Vec<Out> {
        let mut out = Vec::new();
        let facts = self.send_facts(None);
        let actions = dispatch::handle_send(text, false, false, &facts);
        let then = CallThen::Send {
            session_id: self.session_id.clone(),
            sent: Stash {
                text: text.to_owned(),
                ..Stash::default()
            },
        };
        // The box's images aren't this message's.
        self.run_actions_with(&mut out, actions, Some(then), Some(Vec::new()));
        self.commit_into(&mut out);
        out
    }

    // ---- the cleared-from banner and the header's Clear (U07j)

    /// The cleared-from banner's Rewind (`onRewind`, ChatSurface.tsx:2673):
    /// nothing without a cleared-from (`if (!clearedFromSessionId)
    /// return`); else it is forgotten for the bound session (:2676, :2678),
    /// the router goes to the session `/clear` left (:2680) and the toast
    /// says so (:2681).
    pub fn rewind_cleared(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(sid) = self.session_id.clone() else {
            return out;
        };
        let Some(target) = self.cleared_from.get(&sid) else {
            return out;
        };
        let actions = vec![
            Action::ForgetClearedFrom { session: Some(sid) },
            Action::Host(dispatch::Host::Navigate(format!(
                "/?session={}",
                encode_uri_component(&target)
            ))),
            Action::Toast {
                text: "Resuming previous session\u{2026}".into(),
                ms: None,
            },
        ];
        self.run_actions(&mut out, actions, None);
        out
    }

    /// The banner's × (`onDismiss`, ChatSurface.tsx:2683): forgotten for
    /// the bound session, nowhere to go.
    pub fn dismiss_cleared(&mut self) {
        if let Some(sid) = &self.session_id {
            self.cleared_from.remove(sid);
        }
    }

    /// The header's Clear once confirmed (StatusLine's `onClear`,
    /// ChatSurface.tsx:2481): `createNewSession()`, whose new session
    /// remembers this one (:2498, `/clear`'s `.then`), with no toast.
    pub fn clear_session(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        let actions = vec![Action::Call {
            call: SessionCall::CreateNewSession,
            then: Some(Then::Cleared {
                old: self.session_id.clone(),
            }),
        }];
        self.run_actions(&mut out, actions, None);
        out
    }

    /// Runs what `handleSend` / `runNative` did. `delivered` continues the
    /// send whose promise `handleSend` returns (one at most).
    fn run_actions(
        &mut self,
        out: &mut Vec<Out>,
        actions: Vec<Action>,
        delivered: Option<CallThen>,
    ) {
        self.run_actions_with(out, actions, delivered, None);
    }

    /// [`Self::run_actions`]; `images`: what a send with the composer's
    /// images carries (`None`: the box's, as they are now).
    fn run_actions_with(
        &mut self,
        out: &mut Vec<Out>,
        actions: Vec<Action>,
        delivered: Option<CallThen>,
        images: Option<Vec<AttachedImage>>,
    ) {
        let mut delivered = delivered;
        for a in actions {
            match a {
                Action::DeclineAsk { request_id } => out.push(Out::Call {
                    token: None,
                    call: SessionCall::SubmitAskAnswer {
                        request_id,
                        answers: json!([]),
                    },
                }),
                Action::Send {
                    text,
                    images: with_images,
                    opts,
                    expect_session,
                    delivered: d,
                } => {
                    let then = if d { delivered.take() } else { None };
                    // `send`'s `expectSessionId` (CC 2.1.354): the session
                    // switched while the goal was being set.
                    if let Some(expected) = expect_session
                        && self.session_id.as_deref() != Some(expected.as_str())
                    {
                        self.undelivered(out, then, "no session");
                        continue;
                    }
                    let token = then.map(|then| {
                        let t = self.id();
                        self.calls.insert(t, then);
                        t
                    });
                    out.push(Out::Call {
                        token,
                        call: SessionCall::Send {
                            text,
                            images: match (with_images, &images) {
                                (false, _) => Vec::new(),
                                (true, Some(held)) => held.clone(),
                                (true, None) => self.images.clone(),
                            },
                            opts: opts.unwrap_or_default(),
                        },
                    });
                }
                Action::Undelivered { error } => {
                    let then = delivered.take();
                    self.undelivered(out, then, error);
                }
                Action::Announce(msg) => self.announce(out, msg),
                Action::Toast { text, ms: None } => out.push(Out::Notice(text)),
                Action::Toast { text, ms: Some(ms) } => out.push(Out::NoticeFor(text, ms)),
                Action::Host(h) => out.push(Out::Host(h)),
                Action::Call { call, then } => {
                    let token = then.map(|then| {
                        let t = self.id();
                        let entry = match &then {
                            dispatch::Then::GoalStart(g) => CallThen::Goal {
                                images: if g.images {
                                    images.clone().unwrap_or_else(|| self.images.clone())
                                } else {
                                    Vec::new()
                                },
                                delivered: if g.delivered {
                                    delivered.take().map(Box::new)
                                } else {
                                    None
                                },
                                then,
                            },
                            // Not sent, `/plan <text>` goes back in the box.
                            dispatch::Then::PlanSend { .. } => CallThen::Goal {
                                images: Vec::new(),
                                delivered: delivered.take().map(Box::new),
                                then,
                            },
                            _ => CallThen::Native(then),
                        };
                        self.calls.insert(t, entry);
                        t
                    });
                    out.push(Out::Call { token, call });
                }
                Action::Fetch {
                    method,
                    url,
                    headers,
                    body,
                    then,
                } => {
                    let id = FetchId(self.id());
                    self.fetches.insert(id, Req::Native(then));
                    out.push(Out::Fetch(FetchRequest {
                        id,
                        method,
                        url,
                        headers,
                        body,
                    }));
                }
                Action::PromptColor { session_id, color } => {
                    self.prompt_color.set(&session_id, color);
                }
                Action::ClearedFrom { session, from } => {
                    self.cleared_from.insert(&session, &from);
                }
                Action::ForgetClearedFrom { session } => {
                    if let Some(s) = session {
                        self.cleared_from.remove(&s);
                    }
                }
                // The native clipboard write can't fail: its `.then` runs
                // at once.
                Action::Copy { text } => {
                    out.push(Out::Host(dispatch::Host::Copy(text)));
                    let more = dispatch::settle(&Then::Copied, Settled::Call(None));
                    self.run_actions(out, more, None);
                }
            }
        }
    }

    /// The promise `handleSend` returned settled undelivered with `error`
    /// and no send: a typed prompt goes back in the box.
    fn undelivered(&mut self, out: &mut Vec<Out>, then: Option<CallThen>, error: &str) {
        if let Some(CallThen::Send { session_id, sent }) = then {
            self.restore_undelivered(out, session_id, sent, error);
        }
    }

    /// `announce(message)` (ChatSurface.tsx:1924): empty the region, speak
    /// 100 ms later, empty it again 5 s after that.
    fn announce(&mut self, out: &mut Vec<Out>, message: String) {
        let old = self.announce_timer.take();
        self.clear_timer(out, old);
        self.announcement.clear();
        self.announce_next = message;
        self.announce_timer = Some(self.set_timer(out, Timer::Announce, ANNOUNCE_DELAY_MS));
    }

    /// The queue strip's Edit (`liftQueued`, ChatSurface.tsx:1093).
    pub fn queue_edit(&mut self, qid: &str) -> Vec<Out> {
        let token = self.id();
        let session_id = self.session_id.clone();
        self.calls.insert(token, CallThen::Lift { session_id });
        vec![Out::Call {
            token: Some(token),
            call: SessionCall::EditQueued { qid: qid.into() },
        }]
    }

    /// Up (`-1`) / Down (`1`).
    pub fn queue_move(&mut self, qid: &str, dir: f64) -> Vec<Out> {
        vec![Out::Call {
            token: None,
            call: SessionCall::ReorderQueued {
                qid: qid.into(),
                dir,
            },
        }]
    }

    pub fn queue_send_now(&mut self, qid: &str) -> Vec<Out> {
        vec![Out::Call {
            token: None,
            call: SessionCall::SendQueuedNow { qid: qid.into() },
        }]
    }

    /// "Send all now" (the strip's header, and the footer's Ctrl+Enter hint).
    pub fn queue_send_all(&mut self) -> Vec<Out> {
        vec![Out::Call {
            token: None,
            call: SessionCall::SendAllQueuedNow,
        }]
    }

    pub fn queue_remove(&mut self, qid: &str) -> Vec<Out> {
        vec![Out::Call {
            token: None,
            call: SessionCall::CancelQueued { qid: qid.into() },
        }]
    }

    /// A replace-mode `draftInjection` (PromptInput.tsx:563): a lifted
    /// queued message. `recalled` keeps the menus closed.
    pub fn inject(&mut self, text: &str, images: Vec<AttachedImage>, recalled: bool) -> Vec<Out> {
        self.inject_with_options(text, images, recalled, false, false)
    }

    /// CC 2.1.334: a `keepDraft` injection (Edit & retry on a refused prompt)
    /// that appends below an existing non-empty draft instead of overwriting
    /// it, and avoids duplicating when the draft already ends with `text`.
    pub fn inject_keep_draft(
        &mut self,
        text: &str,
        images: Vec<AttachedImage>,
        recalled: bool,
    ) -> Vec<Out> {
        self.inject_with_options(text, images, recalled, false, true)
    }

    /// Full `draftInjection` handler (PromptInput.tsx:690, CC 2.1.334, CC 2.1.348).
    pub fn inject_with_options(
        &mut self,
        text: &str,
        images: Vec<AttachedImage>,
        recalled: bool,
        mode_append: bool,
        keep_draft: bool,
    ) -> Vec<Out> {
        let mut out = Vec::new();
        self.injection_applied = true;
        self.sync_paste_ranges();
        let browsing = self.hist.idx.is_some() && self.hist_shown.as_deref() == Some(&self.value);
        let own_text = if browsing {
            self.hist.stash.clone()
        } else {
            self.value.clone()
        };
        let own_images = if browsing {
            self.hist_images_stash.clone()
        } else {
            self.images.clone()
        };
        if !browsing {
            self.keep_browsed_draft();
        }
        match rules::resolve_injection_merge(
            text,
            mode_append,
            keep_draft,
            &own_text,
            own_images.len(),
        ) {
            rules::InjectionMerge::Keep => {
                // The draft is under an old prompt: it comes back (GF753).
                if browsing {
                    let caret = own_text.len();
                    self.ordinal_counter = js_max(self.ordinal_counter, max_ordinal(&own_images));
                    self.set_value(own_text, caret);
                    self.set_images(own_images);
                }
                if recalled {
                    self.close_pickers();
                }
                self.reset_history();
                self.focus_request = true;
                self.commit_into(&mut out);
                return out;
            }
            rules::InjectionMerge::Append => {
                // The pictures' numbers go on from the draft's (GF720).
                let (next, merged) = if images.is_empty() {
                    (rules::append_to_draft(&own_text, text), own_images)
                } else {
                    rules::merge_into_draft(&own_text, &own_images, text, &images)
                };
                self.reset_history();
                let caret = next.len();
                self.set_value(next.clone(), caret);
                if recalled {
                    self.close_pickers();
                } else {
                    self.refresh_picker_state(&next, caret);
                }
                if !images.is_empty() {
                    self.ordinal_counter = js_max(self.ordinal_counter, max_ordinal(&merged));
                    self.set_images(merged);
                } else if browsing {
                    self.set_images(merged);
                }
                self.focus_request = true;
                self.commit_into(&mut out);
                return out;
            }
            rules::InjectionMerge::Replace => {}
        }
        if rules::should_stash_cleared_draft(&own_text, own_images.len()) && own_text != text {
            self.keep_draft(Stash {
                text: own_text,
                images: own_images,
                paste_ranges: if browsing {
                    Vec::new()
                } else {
                    self.paste_ranges.clone()
                },
            });
        }
        self.reset_history();
        self.set_value(text.to_owned(), text.len());
        if recalled {
            self.close_pickers();
        } else {
            self.refresh_picker_state(text, text.len());
        }
        if !images.is_empty() {
            self.ordinal_counter = js_max(self.ordinal_counter, max_ordinal(&images));
            self.set_images(images);
        } else {
            self.set_images(Vec::new());
        }
        // The injection effect's frame (:615).
        self.focus_request = true;
        self.commit_into(&mut out);
        out
    }

    /// An append-mode `draftInjection` (PromptInput.tsx:572): joins onto
    /// the current draft with a `\n` unless the draft is empty or already
    /// ends with one, leaving attached images and the cleared-draft stash
    /// untouched.
    pub fn append(&mut self, text: &str) -> Vec<Out> {
        let mut out = Vec::new();
        self.injection_applied = true;
        let next = if self.value.is_empty() {
            text.to_owned()
        } else if self.value.ends_with('\n') {
            format!("{}{text}", self.value)
        } else {
            format!("{}\n{text}", self.value)
        };
        let caret = next.len();
        self.set_value(next.clone(), caret);
        self.refresh_picker_state(&next, caret);
        // The injection effect's frame (:615).
        self.focus_request = true;
        self.commit_into(&mut out);
        out
    }

    // ----------------------------------------------------- attachments

    /// `onPaste`'s text half (PromptInput.tsx:1850), before the editor
    /// inserts `pasted` over `sel`: a large paste is recorded (placed by the
    /// next commit's layout effect), and a paste holding invisible
    /// characters is taken over: the cleaned text goes in instead, and the
    /// notice shows. A paste with `\r` is taken over too, its line breaks
    /// as a textarea stores them (LF), which the editor doesn't do itself.
    pub fn paste_text(&mut self, pasted: &str, sel: Selection) -> PasteOutcome {
        let mut o = PasteOutcome::default();
        if pasted.is_empty() {
            return o;
        }
        let plan = intake::paste_plan(pasted);
        if let Some(text) = plan.pending {
            let start = intake::utf16_offset(&self.value, sel.start);
            self.pending_paste = Some(PendingPaste {
                text,
                start,
                end: intake::utf16_offset(&self.value, sel.end.max(sel.start)),
            });
        }
        if plan.removed > 0 || plan.cleaned.contains('\r') {
            o.insert = Some(intake::normalize_newlines(&plan.cleaned));
        }
        if plan.removed > 0 {
            self.note_invisible(&mut o.out, plan.removed, false);
        }
        o
    }

    /// `ingestFiles(files)` (PromptInput.tsx:1671): drag-drop, a paste and
    /// the paperclip all come here. Images over the limit are named in a
    /// toast; the rest get the next ordinals (ids from `env`) and their
    /// `[Image #N] ` tokens at `caret` (the editor's, UTF-8); other files
    /// are appended as `@path` mentions (relative inside the workspace).
    pub fn ingest(
        &mut self,
        files: Vec<Incoming>,
        caret: usize,
        env: &mut dyn claudius_client::ClientEnv,
    ) -> Vec<Out> {
        let mut out = Vec::new();
        self.user_typed = true;
        // CC 2.1.328: in `!` bash mode, any pasted or dropped file (including
        // an image) goes in as its shell-quoted path — never as an `[Image #N]`
        // attachment or `@path` mention.
        if self.is_bash_mode() {
            let paths: Vec<String> = files
                .into_iter()
                .map(|f| match f {
                    Incoming::Image { path, name, .. } | Incoming::File { path, name } => {
                        intake::resolve_dropped_path(path.as_deref(), &name, self.cwd.as_deref())
                    }
                })
                .collect();
            let inserted = rules::bash_mode_file_insert(&paths);
            if !inserted.is_empty() {
                let caret = slash::floor_boundary(&self.value, caret.min(self.value.len()));
                let before = &self.value[..caret];
                let after = &self.value[caret..];
                // A space on each side, unless whitespace is there already.
                let space = |has: bool| if has { "" } else { " " };
                let lead = space(before.is_empty() || before.ends_with(js::is_whitespace));
                let trail = space(after.starts_with(js::is_whitespace));
                let next = format!("{before}{lead}{inserted}{trail}{after}");
                let at = before.len() + lead.len() + inserted.len() + trail.len();
                self.set_value(next, at);
            }
            self.commit_into(&mut out);
            return out;
        }
        let mut dropped: Vec<String> = Vec::new();
        let mut blobs: Vec<(String, String)> = Vec::new();
        let mut oversized: Vec<String> = Vec::new();
        for f in files {
            match f {
                Incoming::Image {
                    name,
                    media_type,
                    size,
                    data,
                    ..
                } => {
                    if size > intake::MAX_IMAGE_BYTES {
                        oversized.push(name);
                        continue;
                    }
                    if let Some(d) = data.filter(|d| !d.is_empty()) {
                        blobs.push((d, media_type));
                    }
                }
                Incoming::File { path, name } => dropped.push(intake::resolve_dropped_path(
                    path.as_deref(),
                    &name,
                    self.cwd.as_deref(),
                )),
            }
        }
        if let Some(notice) = intake::describe_oversized_images(&oversized, intake::MAX_IMAGE_BYTES)
        {
            out.push(Out::Notice(notice));
        }
        let mut next = self.value.clone();
        let mut at = None;
        if !blobs.is_empty() {
            let created: Vec<AttachedImage> = blobs
                .into_iter()
                .map(|(data, media_type)| {
                    self.ordinal_counter += 1.0;
                    AttachedImage {
                        id: env.random_uuid(),
                        ordinal: self.ordinal_counter,
                        data: data.into(),
                        media_type,
                    }
                })
                .collect();
            let ordinals: Vec<f64> = created.iter().map(|im| im.ordinal).collect();
            let mut images = self.images.clone();
            images.extend(created);
            self.set_images(images);
            let caret = slash::floor_boundary(&self.value, caret.min(self.value.len()));
            let tokens = intake::image_tokens(&ordinals);
            // CC 2.1.340: keep pasted image tokens in `dictation.base` while
            // dictating so the next transcript does not overwrite them.
            if self.voice.listening() {
                self.dictation.append_tokens(&tokens);
            }
            next = format!("{}{tokens}{}", &self.value[..caret], &self.value[caret..]);
            at = Some(caret + tokens.len());
        }
        if !dropped.is_empty() {
            next = intake::path_mentions(&next, &dropped);
        }
        if next != self.value || at.is_some() {
            let len = next.len();
            self.set_value(next, at.unwrap_or(len));
        }
        self.commit_into(&mut out);
        out
    }

    /// A chip's X (`removeImageById`, PromptInput.tsx:1889): the image goes,
    /// and its `[Image #N]` tokens with it.
    pub fn remove_image(&mut self, id: &str) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(ordinal) = self
            .images
            .iter()
            .find(|im| im.id == id)
            .map(|im| im.ordinal)
        else {
            return out;
        };
        let next = intake::strip_image_token(&self.value, ordinal);
        let len = next.len();
        self.set_value(next, len);
        let kept = self
            .images
            .iter()
            .filter(|im| im.id != id)
            .cloned()
            .collect();
        self.set_images(kept);
        self.commit_into(&mut out);
        out
    }

    /// The footer hint's `· ignore`.
    pub fn dismiss_hint(&mut self) {
        if let Some((h, rules::HintState::Active)) = self.hint()
            && !self.dismissed_hints.contains(&h.id)
        {
            self.dismissed_hints.push(h.id);
        }
    }

    /// The ignored hint's `· undo`.
    pub fn restore_hint(&mut self) {
        if let Some((h, _)) = self.hint() {
            self.dismissed_hints.retain(|id| *id != h.id);
        }
    }

    // --------------------------------------------------------- results

    /// A session call's promise settled with `value` (`None`: the target
    /// dropped it, a rejected promise).
    ///
    /// `now_ms` is `Date.now()` (a lifted message's history timestamp).
    pub fn call_resolved(&mut self, token: u64, value: Option<Value>, now_ms: f64) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(then) = self.calls.remove(&token) else {
            return out;
        };
        match then {
            CallThen::Send { session_id, sent } => {
                let delivery = value
                    .as_ref()
                    .map_or_else(rules::undelivered, rules::send_delivery);
                if let Err(error) = delivery {
                    self.restore_undelivered(&mut out, session_id, sent, &error);
                }
            }
            CallThen::Pick => {}
            CallThen::Native(then) => {
                let actions = dispatch::settle(&then, Settled::Call(value.as_ref()));
                self.run_actions(&mut out, actions, None);
            }
            CallThen::Goal {
                then,
                images,
                delivered,
            } => {
                let actions = dispatch::settle(&then, Settled::Call(value.as_ref()));
                self.run_actions_with(&mut out, actions, delivered.map(|b| *b), Some(images));
            }
            CallThen::Lift { session_id } => {
                let Some(item) = value.filter(|v| !v.is_null()) else {
                    return out;
                };
                let (text, images) = lifted_row(&item);
                // The row is gone from its session's queue: with the box on
                // another by now, its text goes to that session's draft.
                if session_id.is_some() && session_id != self.session_id {
                    let sent = Stash {
                        text,
                        images,
                        ..Stash::default()
                    };
                    save_to_draft(&mut out, session_id, sent);
                    return out;
                }
                if let Some(sid) = self.session_id.clone()
                    && !claudius_agent::js::trim(&text).is_empty()
                {
                    self.lifted.entry(sid).or_default().push(LiftedPrompt {
                        text: text.clone(),
                        at: now_ms,
                    });
                }
                let mut more = self.inject(&text, images, true);
                out.append(&mut more);
                return out;
            }
        }
        self.commit_into(&mut out);
        out
    }

    /// What `startGoal`'s `setGoal` (call `token`) is followed by, for a
    /// target that makes both calls ([`ComposerTarget::start_goal`]): the
    /// `send`, and whether a failed goal still sends it. Then report the
    /// goal's result with [`Self::goal_settled`] and the send's with
    /// [`Self::call_resolved`], both under `token`.
    ///
    /// [`ComposerTarget::start_goal`]: crate::ComposerTarget::start_goal
    pub fn goal_opening(&self, token: u64) -> Option<(SessionCall, bool)> {
        let Some(CallThen::Goal {
            then: then @ Then::GoalStart(g),
            images,
            ..
        }) = self.calls.get(&token)
        else {
            return None;
        };
        let set = json!({"ok": true});
        dispatch::settle(then, Settled::Call(Some(&set)))
            .into_iter()
            .find_map(|a| match a {
                Action::Send {
                    text,
                    images: with_images,
                    opts,
                    expect_session,
                    ..
                } => Some(SessionCall::Send {
                    text,
                    images: if with_images {
                        images.clone()
                    } else {
                        Vec::new()
                    },
                    opts: claudius_client::queue::SendOpts {
                        expect_session_id: expect_session,
                        ..opts.unwrap_or_default()
                    },
                }),
                _ => None,
            })
            .map(|send| (send, g.send_if_goal_fails))
    }

    /// The goal of a [`Self::goal_opening`] settled: its toast. The typed
    /// prompt then waits for the send's result.
    pub fn goal_settled(&mut self, token: u64, value: Option<Value>) -> Vec<Out> {
        let mut out = Vec::new();
        match self.calls.remove(&token) {
            Some(CallThen::Goal {
                then, delivered, ..
            }) => {
                let mut actions = dispatch::settle(&then, Settled::Call(value.as_ref()));
                actions.retain(|a| !matches!(a, Action::Send { .. } | Action::Undelivered { .. }));
                self.run_actions(&mut out, actions, None);
                if let Some(d) = delivered {
                    self.calls.insert(token, *d);
                }
            }
            // The page was left meanwhile: only the prompt still waits.
            Some(then) => {
                self.calls.insert(token, then);
            }
            None => {}
        }
        self.commit_into(&mut out);
        out
    }

    /// Call `token` is the plan mode a message waits for: the message itself
    /// isn't sent yet.
    fn waits_for_plan_mode(&self, token: u64) -> bool {
        matches!(
            self.calls.get(&token),
            Some(CallThen::Goal {
                then: Then::PlanSend { .. },
                ..
            })
        )
    }

    /// The typed prompt behind call `token`, for the draft of the session it
    /// was sent on, should the composer be gone when the call settles.
    pub fn sent_with(&self, token: u64) -> Option<(String, String, Vec<AttachedImage>)> {
        let then = match self.calls.get(&token)? {
            CallThen::Goal { delivered, .. } => delivered.as_deref()?,
            then => then,
        };
        match then {
            CallThen::Send {
                session_id: Some(id),
                sent,
            } => Some((id.clone(), sent.text.clone(), sent.images.clone())),
            _ => None,
        }
    }

    /// What call `token` carries between the box and its session.
    pub fn outgoing(&self, token: u64) -> Option<(String, Outgoing)> {
        if let CallThen::Lift { session_id } = self.calls.get(&token)? {
            return Some((session_id.clone()?, Outgoing::Lifted));
        }
        let (session, text, images) = self.sent_with(token)?;
        let what = match self.waits_for_plan_mode(token) {
            true => Outgoing::Waiting { text, images },
            false => Outgoing::Message { text, images },
        };
        Some((session, what))
    }

    /// One of the composer's requests settled.
    pub fn fetch_settled(&mut self, id: FetchId, outcome: &FetchOutcome) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(then) = self.fetches.remove(&id) else {
            return out;
        };
        match then {
            Req::Ignore => {}
            Req::Bash(origin, sent) => {
                self.bash_running = false;
                self.sudo_prompt = None;
                self.bash_undelivered(&mut out, origin, sent, outcome);
            }
            Req::Seed(for_id) => {
                if self.session_id.as_deref() != Some(for_id.as_str()) {
                    return out;
                }
                match ok_json(outcome) {
                    Err(()) => {
                        self.seeded_for = Some(for_id);
                        // CC 2.1.348: re-arm the debounced save if the user
                        // already typed before the seed failed.
                        let typed = self.user_typed;
                        if typed {
                            self.dirty = true;
                        }
                        self.seed_landed(&mut out, typed);
                    }
                    Ok(data) => {
                        self.seeded_for = Some(for_id);
                        if self.user_typed {
                            // CC 2.1.348: user beat the seed GET — don't
                            // clobber, but DO save what they typed.
                            self.dirty = true;
                            self.seed_landed(&mut out, true);
                            self.commit_into(&mut out);
                            return out;
                        }
                        let text = data
                            .as_ref()
                            .and_then(|d| d.get("text"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let imgs = draft_images(data.as_ref());
                        let len = text.len();
                        self.set_value(text.clone(), len);
                        self.refresh_picker_state(&text, len);
                        if !imgs.is_empty() {
                            self.ordinal_counter = js_max(self.ordinal_counter, max_ordinal(&imgs));
                        }
                        self.set_images(imgs);
                        self.seed_landed(&mut out, false);
                    }
                }
            }
            Req::Color(for_id) => {
                if self.session_id.as_deref() != Some(for_id.as_str()) {
                    return out;
                }
                // A failed fetch (or a body that isn't JSON) is caught: the
                // state stays.
                if let Ok(data) = ok_json(outcome) {
                    let color = data
                        .as_ref()
                        .and_then(|d| d.get("color"))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    self.prompt_color
                        .loaded(&for_id, data.is_some(), color.as_deref());
                }
            }
            Req::Commands(for_id) => self.commands_settled(for_id, outcome),
            Req::Models(for_id) => self.models_settled(id, for_id, outcome),
            Req::FsList => self.fs_list_settled(id, outcome, &mut out),
            Req::Agents(for_id) => self.agents_settled(id, for_id, outcome, &mut out),
            Req::EmojiSetting => self.emoji_setting_settled(id, outcome),
            Req::SpellcheckSetting => self.spellcheck_setting_settled(id, outcome),
            Req::Native(then) => {
                let actions = dispatch::settle(&then, Settled::Fetch(outcome));
                self.run_actions(&mut out, actions, None);
            }
        }
        self.commit_into(&mut out);
        out
    }

    /// A timer the model armed fired.
    pub fn timer_fired(&mut self, id: TimerId) -> Vec<Out> {
        let mut out = Vec::new();
        match self.timers.remove(&id) {
            Some(Timer::Save) => {
                if self.save_timer == Some(id) {
                    self.save_timer = None;
                }
                if let Some(p) = self.pending_draft.take() {
                    let body = rules::draft_body(&p.text, &p.images);
                    self.fetch(
                        &mut out,
                        "PUT",
                        draft_url(&p.session_id),
                        Some(body),
                        Req::Ignore,
                    );
                }
            }
            Some(Timer::Notice) => {
                if self.notice_timer == Some(id) {
                    self.notice_timer = None;
                }
                self.invisible_notice = None;
            }
            Some(Timer::Announce) => {
                self.announcement = std::mem::take(&mut self.announce_next);
                self.announce_timer =
                    Some(self.set_timer(&mut out, Timer::Unannounce, ANNOUNCE_MS));
            }
            Some(Timer::Unannounce) => {
                if self.announce_timer == Some(id) {
                    self.announce_timer = None;
                }
                self.announcement.clear();
            }
            Some(Timer::VoiceSendTail) => {
                if self.voice_send_timer == Some(id) {
                    self.voice_send_timer = None;
                }
                self.voice_send_tail_timeout(&mut out);
            }
            Some(Timer::VoiceHidden) => {
                if self.voice_hidden_timer == Some(id) {
                    self.voice_hidden_timer = None;
                }
                self.voice_hidden_timeout(&mut out);
            }
            None => {}
        }
        out
    }
}

/// `sent` into `session`'s saved draft ([`Out::SaveToDraft`]).
fn save_to_draft(out: &mut Vec<Out>, session: Option<String>, sent: Stash) {
    if sent.text.is_empty() && sent.images.is_empty() {
        return;
    }
    if let Some(session) = session.filter(|s| !s.is_empty()) {
        out.push(Out::SaveToDraft {
            session,
            text: sent.text,
            images: sent.images,
        });
    }
}

fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

#[cfg(test)]
mod tests;
