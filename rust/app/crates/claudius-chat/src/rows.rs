//! The transcript's rows: what `MessageList.tsx` renders for a session, as
//! data. [`rows`] reads a [`ChatState`] (what `useSession` returns) and the
//! view's options and gives the list, top to bottom; the view draws one
//! list item per [`Row`]. No GPUI here.
//!
//! Each rule cites the component it comes from. The React list is one
//! scroll container of turns (`<section>`s) holding message `<div>`s, each
//! followed by the system pills anchored to it; the rows flatten that:
//!
//! 1. the top sentinel (`hasMoreAbove`) or "Beginning of conversation"
//!    (more than 20 messages and nothing older),
//! 2. the pills anchored to no message (`afterMessageUuid: ""`),
//! 3. every visible message in chronological order
//!    (`sortMessagesByChronology`, as the hook returns them), each followed
//!    by its own pills,
//! 4. the working row, when a turn is running and no question waits.
//!
//! An empty transcript with nothing older shows the splash or "Catching
//! up…" instead ([`Placeholder`]), with the unanchored pills under it.
//!
//! **Native additions** (not in the React list): text over
//! [`FOLD_BYTES`] folds behind "Show more" (U00a: a row's markdown is laid
//! out in one frame, and a 12–30 KB row cost up to 281 ms), unless it is
//! still streaming or the user expanded it; expansion and every card's
//! open state are keys in [`ViewOptions::toggled`] (the components'
//! `useState`s).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use claudius_client::link_cwd::CwdMarker;
use claudius_client::sdk_filters::is_real_user_display_message;
use claudius_client::state::ChatState;
use claudius_client::task_status::TaskInfo;
use claudius_client::{
    AttachedImage, DisplayBlock, DisplayMessage, RateLimitHit, RateLimitInfo, Role, SubagentRetry,
    SystemEntry, SystemEntryKind,
};
use serde_json::Value;

use crate::cards::{self, Card, CardKind, FileLink, Reads};
use crate::clock::ClockOptions;
use crate::link_cwd::link_cwd_by_message;
use crate::prepass;
use crate::rate_limit::{self, Levers};
use crate::source::{Changed, Parts};
use crate::text::{self, Segment, truthy};
use crate::verbose::{self, Verbose};

/// Text longer than this many bytes folds (the U00a spike's `--row-cap`).
pub const FOLD_BYTES: usize = 4096;

/// `useRateLimitWarningPct`'s default threshold (`DEFAULT_PCT`).
pub const RATE_LIMIT_WARNING_PCT: f64 = 50.0;

/// What the view decides on top of the session's state.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewOptions {
    /// The chat's level (`effectiveVerbose`: focus mode forces
    /// ultra-compact).
    pub verbose: Verbose,
    /// `session.catchingUp`: a switched-to session still replaying (U01k's
    /// switch lifecycle; not in `ChatState` yet).
    pub catching_up: bool,
    /// Fold text past this many bytes ([`FOLD_BYTES`]).
    pub fold_bytes: usize,
    /// The rate-limit pill's threshold, percent (Settings).
    pub rate_limit_warning_pct: f64,
    /// Toggle keys the user clicked ([`Toggle::key`]): each inverts its
    /// card's default (open under ultra-verbose, else closed; a bash block
    /// starts open; folded text starts folded).
    pub toggled: HashSet<String>,
    /// The workspace the cards link files into (`useFileLink`); `None`
    /// before it's known, so paths are plain text.
    pub file_link: Option<FileLink>,
    /// `useMediaPreferences().showPreviews` (default on).
    pub show_previews: bool,
    /// `useEditor().editor`: the "Open" link's editor (`EDITORS`).
    pub editor: String,
    /// `useWorkflowSizeGuideline`: the effective size a live workflow shows.
    pub workflow_size: String,
    /// The Workflow / ProposeGoal cards first seen without a result (their
    /// key): they stay open once it lands, as React's mount-time
    /// `useState(!result)` does ([`crate::cards::WorkflowCard::live_default`]).
    pub opened_live: HashSet<String>,
    /// `showMessageTimestamps` (CC 2.1.290, default on): the bubbles' times
    /// always show; off, they show while the row is hovered
    /// (`UserMessage.tsx:92`, `AssistantMessage.tsx:85`). Ultra-verbose
    /// always shows them.
    pub show_timestamps: bool,
    /// `SystemPillLevers`: the rate-limit pill's burn-down chips and plan
    /// tier ([`crate::rate_limit::details`]).
    pub levers: Levers,
    /// `useAutoContinueAtUsageLimit` (CC 2.1.234, the user-scope
    /// `autoContinueAtUsageLimit`, default off): the hit panel says
    /// "Continuing automatically at …" with a Cancel.
    pub auto_continue: bool,
    /// `useClockOptions` (CC 2.1.257, U22f4a3): resolved `timeFormat` /
    /// `timeZone` overrides for bubble timestamps and conversation-reset
    /// dividers.
    pub clock: ClockOptions,
    /// Active transcript find query `(query, match_case)` (CC 2.1.327):
    /// collapsed Edit/MultiEdit/Write/NotebookEdit cards open while this
    /// query matches their file text and close again when it clears.
    pub find_query: Option<(String, bool)>,
    /// The cards a click closed while the query matches them, and whether
    /// each was open without the search (a click opens it so again).
    pub search_closed: std::collections::HashMap<String, bool>,
}

impl Default for ViewOptions {
    fn default() -> Self {
        ViewOptions {
            verbose: Verbose::Normal,
            catching_up: false,
            fold_bytes: FOLD_BYTES,
            rate_limit_warning_pct: RATE_LIMIT_WARNING_PCT,
            toggled: HashSet::new(),
            file_link: None,
            show_previews: true,
            editor: "vscode".into(),
            workflow_size: "medium".into(),
            opened_live: HashSet::new(),
            show_timestamps: true,
            levers: Levers::default(),
            auto_continue: false,
            clock: ClockOptions::default(),
            find_query: None,
            search_closed: std::collections::HashMap::new(),
        }
    }
}

/// A clickable part of a row: its key in [`ViewOptions::toggled`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Toggle {
    /// "Show more" on a folded text (message uuid, block index).
    Fold(String, usize),
    /// A thinking card (message uuid, block index).
    Thinking(String, usize),
    /// A tool card (message uuid, block index); its parts key under it
    /// (`tool:{uuid}:{index}/{part}`, [`crate::cards`]).
    Tool(String, usize),
    /// A peer message's header (`PeerMessageHeader`'s toggle).
    Peer(String),
    /// A `!`-mode bash block's header (message uuid, segment index).
    Bash(String, usize),
    /// A pill's expandable body (reminder text, hook stderr, compaction
    /// summary), by entry uuid.
    Pill(String),
}

impl Toggle {
    pub fn key(&self) -> String {
        match self {
            Toggle::Fold(u, i) => format!("fold:{u}:{i}"),
            Toggle::Thinking(u, i) => format!("thinking:{u}:{i}"),
            Toggle::Tool(u, i) => format!("tool:{u}:{i}"),
            Toggle::Peer(u) => format!("peer:{u}"),
            Toggle::Bash(u, i) => format!("bash:{u}:{i}"),
            Toggle::Pill(u) => format!("pill:{u}"),
        }
    }

    /// Whether this toggle is a card whose default follows the level
    /// (cleared when `expand_all` flips, as `ThinkingBlock` / `ToolCall`
    /// re-apply `defaultOpen`).
    pub fn follows_level(key: &str) -> bool {
        key.starts_with("thinking:") || key.starts_with("tool:")
    }

    /// The keys of `key`'s parts (`{key}/…`, and a nested call's file
    /// preview), which reset when the card flips (React unmounts the body).
    pub fn is_part_of(part: &str, key: &str) -> bool {
        let under = |s: &str| s.strip_prefix(key).is_some_and(|r| r.starts_with('/'));
        under(part) || part.strip_prefix("preview:").is_some_and(under)
    }
}

/// `transcriptPlaceholder`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placeholder {
    /// The scroll list.
    List,
    /// "Catching up…", or "Disconnected — reconnecting…" while the stream
    /// is down.
    CatchingUp { disconnected: bool },
    /// `SplashScreen`.
    Splash,
}

/// The transcript as rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Transcript {
    pub placeholder: Placeholder,
    /// With a placeholder: the unanchored pills under it.
    pub rows: Vec<Row>,
    /// `lastUserUuid`: the chronologically latest real prompt (the list
    /// jumps to the bottom when it changes, after the replay).
    pub last_user_uuid: String,
    /// `replaying`.
    pub replaying: bool,
}

/// What [`RowBuilder::update`] did to the transcript it was handed.
#[derive(Debug, PartialEq)]
pub enum Updated {
    /// A full build replaced it; the transcript it replaced.
    Built(Transcript),
    /// Only these rows (indices into its `rows`) were replaced, each by
    /// its new row under the same key (a message's, or the working row's
    /// when the stream dropped, U05y); none when no shown row changed.
    Rows(Vec<usize>),
    /// Patched without a full build (U05w): `splices` (in order, each at
    /// an index into the rows the ones before it left), then `rows`
    /// replaced in place as in [`Updated::Rows`] (indices into the new
    /// rows). `last_user_uuid` or `replaying` may have changed too.
    Spliced {
        rows: Vec<usize>,
        splices: Vec<Splice>,
    },
}

/// Rows `at..at + removed` replaced by `inserted` new ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Splice {
    pub at: usize,
    pub removed: usize,
    pub inserted: usize,
}

/// One list item.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// The top sentinel: "Scroll up for older messages", or "Loading older
    /// messages…" while a page is on its way.
    Older {
        loading: bool,
    },
    /// "Beginning of conversation".
    Beginning,
    System(SystemRow),
    /// Shared: a message that didn't change keeps its row between builds
    /// ([`RowBuilder`]).
    User(Arc<UserRow>),
    Assistant(Arc<AssistantRow>),
    /// `WorkingRow`: "Claude is working…", or "Disconnected —
    /// reconnecting…".
    Working {
        disconnected: bool,
    },
}

impl Row {
    /// `==`, without comparing a message row a build kept to itself.
    pub fn same(&self, other: &Row) -> bool {
        match (self, other) {
            (Row::User(a), Row::User(b)) => Arc::ptr_eq(a, b) || a == b,
            (Row::Assistant(a), Row::Assistant(b)) => Arc::ptr_eq(a, b) || a == b,
            _ => self == other,
        }
    }

    /// A stable identity for the list.
    pub fn key(&self) -> String {
        match self {
            Row::Older { .. } => "older".into(),
            Row::Beginning => "beginning".into(),
            Row::System(s) => format!("s:{}", s.uuid),
            Row::User(u) => format!("m:{}", u.uuid),
            Row::Assistant(a) => format!("m:{}", a.uuid),
            Row::Working { .. } => "working".into(),
        }
    }
}

/// A Lucide icon by its lucide-react name (`claudius_gpui_theme::icons`).
pub type IconRef = &'static str;

/// A pill's text tone (the Tailwind class it maps to).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// `text-[var(--muted)]`.
    Muted,
    Emerald,
    Sky,
    Amber,
    Violet,
    Red,
}

/// One `SystemPill`.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemRow {
    pub uuid: String,
    pub kind: SystemEntryKind,
    pub pill: Pill,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pill {
    /// The one-line pill: icon, label, `×count` (over 1), `— detail`.
    Plain {
        icon: IconRef,
        icon_tone: Tone,
        /// `text-amber-400` for a warning-level info line, else muted.
        row_tone: Tone,
        label: String,
        count: Option<f64>,
        detail: Option<String>,
    },
    /// `CompactBoundaryDivider`: a rule with the stats and the summary
    /// toggle.
    Compaction {
        label: String,
        stats: Option<String>,
        detail: Option<String>,
        /// The summary without its `<tools-used-before-summary>` tag line
        /// (`splitCompactSummaryTools`).
        summary: Option<Arc<str>>,
        /// The tag's tool names: "Tools called before this summary:".
        tools: Vec<String>,
        expanded: bool,
        /// "Earlier messages aren't loaded…": the resumed transcript's path.
        earlier_saved_in: Option<String>,
    },
    /// `ConversationResetDivider`.
    Reset {
        label: String,
        detail: Option<String>,
        at_ms: Option<f64>,
    },
    /// `RateLimitPill`: the headline, `· resets <clock>`, the live
    /// countdown ([`crate::rate_limit::pill_countdown`], U06e) and the
    /// lines under it ([`crate::rate_limit::details`]); both read the
    /// clock, so the view asks as it draws.
    RateLimit {
        headline: String,
        tone: RateTone,
        /// `liveReset`: epoch seconds; the later window when both the plan
        /// and the overage bucket are out.
        resets_at: Option<f64>,
        info: Box<RateLimitInfo>,
    },
    /// `SystemReminderPill`.
    Reminder {
        title: &'static str,
        body: Arc<str>,
        expanded: bool,
    },
    /// `HookFailurePill`: red, the first lines of stderr under it.
    HookFailure {
        label: String,
        detail: Option<String>,
        stderr: Option<Arc<str>>,
        expanded: bool,
    },
    /// The model-refusal box (SystemPill.tsx:197-219).
    Refusal {
        label: String,
        detail: Option<String>,
        /// `entry.refusedUserMessageUuid`: the refused turn was the user's,
        /// so "Edit & retry" shows (U21p1); it loads that prompt into the
        /// composer ([`refused_prompt`]).
        retry: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateTone {
    Rejected,
    Warning,
    Plain,
}

/// Folded or not.
#[derive(Clone, Debug, PartialEq)]
pub enum Fold {
    /// Fits, or still streaming.
    Whole,
    /// The shown part (markdown, any fence closed) and how much is hidden.
    Folded {
        shown: Arc<str>,
        hidden_bytes: usize,
    },
    /// The user expanded it ("Show less").
    Expanded,
}

/// `PeerMessageHeader`: the one-line preview, collapse state, and sender
/// lookup fields (`PeerMessageHeader.tsx:33-57`).
#[derive(Clone, Debug, PartialEq)]
pub struct PeerRow {
    pub preview: String,
    pub open: bool,
    /// Display name (`peer.name ?? peer.from`).
    pub label: String,
    /// Sender address (`origin.from`).
    pub from: String,
    /// Kernel-verified pid of the sending CLI process (`origin.verifiedPeerPid`).
    pub pid: Option<f64>,
    /// Per-message id (`origin.msg_id`).
    pub msg_id: Option<String>,
    /// Decoded message body — fallback key for finding the sender.
    pub body: String,
}

/// `UserMessage`.
#[derive(Clone, Debug, PartialEq)]
pub struct UserRow {
    pub uuid: String,
    /// Dimmed "Sending…" until the model has it.
    pub pending: bool,
    pub created_at: Option<f64>,
    /// The latest prompt (sticky at the top of its turn in React).
    pub pinned: bool,
    /// `PeerMessageHeader`: the one-line preview, collapse state, and lookup key.
    pub peer: Option<PeerRow>,
    pub goal_badge: bool,
    pub suggested_badge: bool,
    /// The body; empty while a peer message is collapsed.
    pub body: Vec<UserSegment>,
    /// The footer row shows (`UserMessage.tsx:167`: with the body, as
    /// `ChatSurface` always hands `onRewind`): Copy, the time, Restore
    /// files and Rewind here.
    pub footer: bool,
    /// Pure `!cmd` echo: no badges, no actions.
    pub pure_bash: bool,
    /// `isBashIOOnlyText` of its text (CC 2.1.354): only bash-IO blocks,
    /// whitespace between them allowed. A finished `!` command as the
    /// latest prompt doesn't jump a scrolled-up reader to the bottom
    /// ([`crate::scroll_gate`]).
    pub bash_io_only: bool,
    /// "Copy"'s text (`text && !isPureBashEcho`): the text blocks joined.
    pub copy: Option<Arc<str>>,
    /// Restore files (with a session) and Rewind here show: not a pure
    /// echo, and not still pending (U27, CC 2.1.295: no record yet).
    pub actions: bool,
    /// The folder its file links resolve against (U21p11a,
    /// `linkCwdByMessage`): `None` for the workspace root.
    pub link_cwd: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UserSegment {
    /// `InlineUserText` through `<Markdown breaks literalAsterisks>`
    /// (already prepared: [`prepass::keep_literal_asterisks`],
    /// [`prepass::preserve_lone_backslashes`], [`text::user_markdown`]).
    /// `too_deep`: `isMarkdownTooDeep`, so `text` is the raw text, shown
    /// plain with `Markdown`'s note (`PlainMarkdownFallback`).
    Markdown {
        text: Arc<str>,
        fold: Fold,
        too_deep: bool,
    },
    /// `InlineUserText`'s empty text.
    Plain { text: Arc<str> },
    /// `InlineUserText`'s image branch: the text with a thumbnail at each
    /// `[Image #N]` token whose ordinal is an attached image.
    Images { parts: Vec<InlinePart> },
    /// `BashIOBlock`.
    Bash {
        command: String,
        stdout: String,
        stderr: String,
        open: bool,
    },
}

/// A piece of [`UserSegment::Images`].
#[derive(Clone, Debug, PartialEq)]
pub enum InlinePart {
    /// `whitespace-pre-wrap` text.
    Text(Arc<str>),
    /// A 48 px thumbnail and its `#N` caption.
    Image(Thumb),
}

/// An attached image's thumbnail (`AttachedImage`).
#[derive(Clone, Debug, PartialEq)]
pub struct Thumb {
    /// The token's number (`Number(m[1])`).
    pub ordinal: f64,
    pub media_type: String,
    /// Base64, as the message holds it.
    pub data: Arc<str>,
}

/// `AssistantMessage`.
#[derive(Clone, Debug, PartialEq)]
pub struct AssistantRow {
    pub uuid: String,
    /// `streamingLive`: streaming and the stream is up (the pulsing dot and
    /// "streaming…").
    pub streaming_live: bool,
    pub aborted: bool,
    /// "Error · server error" (`errorTag` with `_` as spaces).
    pub error_label: Option<String>,
    /// Its `title`: "The model turn ended with an error: server_error"
    /// (AssistantMessage.tsx:120, the tag as it is).
    pub error_title: Option<String>,
    pub created_at: Option<f64>,
    pub blocks: Vec<AssistantBlock>,
    /// `RateLimitHitPanel`'s hit (U06e: [`crate::rate_limit::hit_panel`],
    /// at the view's clock).
    pub rate_limit_hit: Option<Box<RateLimitHit>>,
    /// `OpusHighDemandPanel`.
    pub opus_high_demand: bool,
    /// The folder its file links resolve against, its cards' and its
    /// subagent trails' too (U21p11a, `linkCwdByMessage`): `None` for the
    /// workspace root.
    pub link_cwd: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AssistantBlock {
    /// `<Markdown math>`, after [`prepass::preserve_lone_backslashes`]
    /// and [`crate::math::prepare`]; `math` is false past the pathological dollar
    /// runs. `too_deep`: `isMarkdownTooDeep`, so `text` is the raw text,
    /// shown plain with the note.
    Text {
        index: usize,
        text: Arc<str>,
        fold: Fold,
        too_deep: bool,
        math: bool,
    },
    /// `ThinkingBlock`.
    Thinking {
        index: usize,
        label: &'static str,
        open: bool,
        body: ThinkingBody,
    },
    /// A tool call's card ([`crate::cards`]), boxed: a card is much bigger
    /// than the other blocks.
    Tool(Box<ToolRow>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ThinkingBody {
    Text(Arc<str>),
    /// The italic note: redacted, still streaming, or no trace.
    Note(&'static str),
}

/// A `tool_use` block's card ([`crate::cards`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ToolRow {
    pub index: usize,
    pub id: String,
    pub name: String,
    pub card: Card,
}

impl ToolRow {
    pub fn open(&self) -> bool {
        self.card.open()
    }
}

/// [`rows`] that keeps what didn't change between builds: a message equal
/// to the last build's (and kept the same blocks), under the same level,
/// fold size and toggles, keeps its row unless it read a session-wide
/// input that moved (U05y, [`Stale`]); a rebuilt row keeps the `Arc` of
/// any text that didn't change. So a streaming delta rebuilds one row
/// (U00a: the stream must not cost the whole transcript per delta).
///
/// [`Self::update`] takes the source's hint (U05d): when only some
/// messages changed (a stream delta), their rows are replaced in the last
/// build's transcript without walking the others, as long as nothing the
/// walk decides moves (the order, which messages show, the options);
/// otherwise it builds as [`Self::build`] does.
#[derive(Default)]
pub struct RowBuilder {
    /// The last build, and where its messages sit (for a patch).
    last: Option<Last>,
    /// Rows the last build (or patch) made rather than kept.
    rebuilt: usize,
    cache: HashMap<String, Arc<str>>,
    next: HashMap<String, Arc<str>>,
    /// The last build's message rows, in order.
    memo: Vec<Option<Box<Memo>>>,
    /// Where each uuid sits in `memo`, built only when a message moved.
    memo_index: Option<HashMap<String, usize>>,
    memo_next: Vec<Option<Box<Memo>>>,
    /// The next in-order `memo` slot to try.
    cursor: usize,
    inputs: Option<Inputs>,
    /// The folder each row's file links resolve against (U21p11a).
    links: Arc<LinkCwds>,
}

/// `linkCwdByMessage` over the last build's (or patch's) messages
/// (U21p11a, [`link_cwd_by_message`]): each row's folder, and the markers
/// it was worked out from. A row carries its folder
/// ([`UserRow::link_cwd`], [`AssistantRow::link_cwd`]), so a row whose
/// folder moved is made again; its markdown reads it as it draws
/// ([`RowBuilder::link_cwd`]).
#[derive(Debug, Default)]
pub(crate) struct LinkCwds {
    markers: Vec<CwdMarker>,
    /// The rows whose folder isn't the root, by uuid.
    by_uuid: HashMap<String, Arc<str>>,
}

impl LinkCwds {
    /// The folders of `uuids` (in `MessageList`'s order) under `state`'s
    /// markers.
    fn of<'a>(uuids: impl IntoIterator<Item = &'a str>, state: &ChatState) -> LinkCwds {
        LinkCwds {
            markers: state.cwd_markers.clone(),
            by_uuid: link_cwd_by_message(uuids, &state.cwd_markers),
        }
    }

    /// Row `uuid`'s folder; `None` for the root.
    pub(crate) fn get(&self, uuid: &str) -> Option<&Arc<str>> {
        self.by_uuid.get(uuid)
    }
}

/// The folder `row` was built with (U21p11a).
fn row_link_cwd(row: Option<&Row>) -> Option<&Arc<str>> {
    match row? {
        Row::User(u) => u.link_cwd.as_ref(),
        Row::Assistant(a) => a.link_cwd.as_ref(),
        _ => None,
    }
}

/// The last build's layout over the state's messages.
struct Last {
    /// Its row count.
    rows: usize,
    /// Each state message's position in the chronological order (`memo`'s).
    pos_of: Vec<usize>,
    /// Each chronological position's row in `transcript.rows`.
    row_at: Vec<Option<usize>>,
    /// Where the order ends, for a message appended after it (U05w).
    tail: Tail,
    /// `lastUserUuid`'s pass over the order, for one appended after it.
    user: LastUser,
}

/// The end of [`chronological`]'s pass: the latest time a message sorts
/// by, and the last finite `createdAt` in list order (what a message
/// without one sorts by).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tail {
    max_at: f64,
    last_at: f64,
}

impl Tail {
    const START: Tail = Tail {
        max_at: f64::NEG_INFINITY,
        last_at: f64::NEG_INFINITY,
    };

    /// The time the next message in list order sorts by (that message
    /// seen).
    fn next(&mut self, created_at: Option<f64>) -> f64 {
        let at = match created_at {
            Some(t) if t.is_finite() => {
                self.last_at = t;
                t
            }
            _ if self.last_at == f64::NEG_INFINITY => 0.0,
            _ => self.last_at,
        };
        self.max_at = self.max_at.max(at);
        at
    }
}

/// [`last_user_uuid`]'s pass: the real prompt with the latest `createdAt`
/// so far (and its time), and the last real prompt.
#[derive(Clone, Debug, PartialEq)]
struct LastUser {
    best: String,
    best_at: f64,
    fallback: String,
}

impl LastUser {
    /// `lastUserUuid`.
    fn uuid(&self) -> &str {
        if self.best.is_empty() {
            &self.fallback
        } else {
            &self.best
        }
    }

    /// The pass carried on over `more` (each with `real`).
    fn then<'a>(&self, more: impl Iterator<Item = (&'a DisplayMessage, bool)>) -> LastUser {
        let mut out = self.clone();
        for (m, real) in more {
            if !real {
                continue;
            }
            out.fallback.clone_from(&m.uuid);
            if let Some(at) = m.created_at
                && at >= out.best_at
            {
                out.best_at = at;
                out.best.clone_from(&m.uuid);
            }
        }
        out
    }
}

/// A row a patch rebuilds: its position, its message, the blocks it keeps
/// (none when hidden), for a message that didn't change its memo's
/// classification, and whether it showed before.
struct Work {
    pos: usize,
    message: Arc<DisplayMessage>,
    kept: Option<Vec<usize>>,
    real: Option<bool>,
    shown: bool,
}

/// A splice a patch makes, at an index into the rows before it.
struct Op {
    at: usize,
    kind: OpKind,
}

enum OpKind {
    /// A reply that hides (its position): its row and pills go.
    Hide(usize),
    /// The appended messages' rows and pills (each shown one's position
    /// and offset in `rows`), the working row coming or going.
    Tail {
        rows: Vec<Row>,
        remove_working: bool,
        placed: Vec<(usize, usize)>,
    },
    /// A reply that shows (its position): its row and pills.
    Show(usize, Vec<Row>),
    /// A message's pills (or the unanchored ones), rebuilt.
    Run(Vec<Row>),
}

impl OpKind {
    /// The order of ops at one index, bottom up: each goes in front of
    /// the ones before it.
    fn rank(&self) -> (u8, usize) {
        match self {
            OpKind::Hide(_) => (0, 0),
            OpKind::Tail { .. } => (1, 0),
            OpKind::Show(pos, _) => (2, usize::MAX - pos),
            OpKind::Run(_) => (3, 0),
        }
    }
}

/// A message, its row (none when the level hides it) and what that was
/// built from.
struct Memo {
    /// The state's own `Arc` (U05t): shared, not copied, so a message the
    /// next state still holds compares by pointer ([`same_message`]). The
    /// memo holding it keeps the client's next write to it a copy.
    message: Arc<DisplayMessage>,
    /// `isRealUserDisplayMessage` (a regex classification, so kept).
    real: bool,
    kept: Vec<usize>,
    /// What the message's cards read besides it, one per `tool_use` block.
    joins: Vec<Join>,
    /// The session-wide inputs its row read (U05y; none for a prompt's,
    /// whose inputs are its badges and the pin, by uuid).
    reads: Reads,
    row: Option<Row>,
}

/// The session state a `tool_use` block's card reads: its task (by
/// tool_use id), and a Task's subagent messages and retry progress.
#[derive(Clone, Debug, PartialEq)]
struct Join {
    task: Option<TaskInfo>,
    inner: Option<Vec<Arc<DisplayMessage>>>,
    retry: Option<SubagentRetry>,
}

/// The first progress entry under `id` with a retry (what
/// `findSubagentRetry` can return while the Task runs).
fn retry_under<'a>(state: &'a ChatState, id: &str) -> Option<&'a SubagentRetry> {
    state.tool_progress.values().find_map(|p| {
        (p.parent_tool_use_id.as_deref() == Some(id))
            .then_some(p.subagent_retry.as_ref())
            .flatten()
    })
}

/// Whether `joins` is what `m`'s cards read now.
fn joins_match(
    joins: &[Join],
    m: &DisplayMessage,
    tasks: &HashMap<&str, &TaskInfo>,
    state: &ChatState,
) -> bool {
    let mut it = joins.iter();
    for block in &m.blocks {
        let DisplayBlock::ToolUse { id, name, .. } = block else {
            continue;
        };
        let Some(j) = it.next() else {
            return false;
        };
        if j.task.as_ref() != tasks.get(id.as_str()).copied() {
            return false;
        }
        if CardKind::of(name) == CardKind::Task {
            let inner = state.subagent_messages.get(id.as_str());
            let same_inner = match (&j.inner, inner) {
                (None, None) => true,
                (Some(a), Some(b)) => {
                    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_message(x, y))
                }
                _ => false,
            };
            if !same_inner || j.retry.as_ref() != retry_under(state, id) {
                return false;
            }
        }
    }
    it.next().is_none()
}

/// The [`Join`]s of `m` as the state has them.
fn joins_of(m: &DisplayMessage, tasks: &HashMap<&str, &TaskInfo>, state: &ChatState) -> Vec<Join> {
    m.blocks
        .iter()
        .filter_map(|block| {
            let DisplayBlock::ToolUse { id, name, .. } = block else {
                return None;
            };
            let task = CardKind::of(name) == CardKind::Task;
            Some(Join {
                task: tasks.get(id.as_str()).map(|t| (*t).clone()),
                inner: task
                    .then(|| state.subagent_messages.get(id.as_str()).cloned())
                    .flatten(),
                retry: task.then(|| retry_under(state, id).cloned()).flatten(),
            })
        })
        .collect()
}

/// The session-wide inputs a message row reads besides its message.
#[derive(PartialEq)]
struct Inputs {
    opts: ViewOptions,
    last_user: String,
    goals: indexmap::IndexSet<String>,
    suggested: indexmap::IndexSet<String>,
    pending_ask: Option<String>,
    disconnected: bool,
}

/// `serde_json` equality, walking objects in order (`preserve_order`): an
/// unchanged object keeps its key order, so this is a straight scan where
/// `Value`'s own `==` looks every key up. Reordered keys read as a change
/// (the row is rebuilt).
fn value_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((ka, va), (kb, vb))| ka == kb && value_eq(va, vb))
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| value_eq(p, q))
        }
        _ => a == b,
    }
}

fn block_eq(a: &DisplayBlock, b: &DisplayBlock) -> bool {
    match (a, b) {
        (
            DisplayBlock::ToolUse {
                id,
                name,
                input,
                result,
                started_at,
            },
            DisplayBlock::ToolUse {
                id: id2,
                name: name2,
                input: input2,
                result: result2,
                started_at: started_at2,
            },
        ) => {
            id == id2
                && name == name2
                && result == result2
                && started_at == started_at2
                && value_eq(input, input2)
        }
        _ => a == b,
    }
}

/// [`message_eq`], first by pointer (U05t): a message whose `Arc` didn't
/// change needs no field compare (the client copies a shared message
/// before it writes it, and a memo's `Arc` keeps every message it
/// compares against shared).
fn same_message(a: &Arc<DisplayMessage>, b: &Arc<DisplayMessage>) -> bool {
    Arc::ptr_eq(a, b) || message_eq(a, b)
}

/// What a change of options moves (U05w, U05y): `None` when every row
/// reads it (the level: which messages, blocks and pills show and every
/// card's default; the fold size: every long text), else the rows' reads
/// it touches and whether the rate-limit pills' threshold moved. The
/// rest reads nothing a message row shows: `catching_up` only the
/// placeholder (no message rows), the toggles only their owners' rows
/// ([`key_owner`]), and `show_timestamps`, `levers` and `auto_continue`
/// are read as the view draws. Every field is named, so a new option
/// fails to compile here until it's sorted.
fn moved_options(a: &ViewOptions, b: &ViewOptions) -> Option<(Reads, bool)> {
    let ViewOptions {
        verbose,
        catching_up: _,
        fold_bytes,
        rate_limit_warning_pct,
        toggled: _,
        file_link,
        show_previews,
        editor,
        workflow_size,
        opened_live: _,
        show_timestamps: _,
        levers: _,
        auto_continue: _,
        clock: _,
        find_query,
        search_closed: _,
    } = a;
    if *verbose != b.verbose || *fold_bytes != b.fold_bytes {
        return None;
    }
    let reads = Reads {
        file_link: *file_link != b.file_link,
        show_previews: *show_previews != b.show_previews,
        editor: *editor != b.editor,
        workflow_size: *workflow_size != b.workflow_size,
        find_query: *find_query != b.find_query,
        ..Reads::default()
    };
    Some((reads, *rate_limit_warning_pct != b.rate_limit_warning_pct))
}

/// The uuids in one set and not the other: the prompts whose goal or
/// suggestion badge may have changed (`UserMessage`'s `fromGoal` /
/// `suggested`, `MessageList.tsx:699-700`).
fn badge_moves<'a>(
    old: &'a indexmap::IndexSet<String>,
    new: &'a indexmap::IndexSet<String>,
    out: &mut HashSet<&'a str>,
) {
    if old != new {
        out.extend(old.symmetric_difference(new).map(String::as_str));
    }
}

/// Which kept rows a build makes again for the session-wide inputs that
/// changed since the last one (U05y).
enum Stale<'a> {
    /// Every row: a first build, a new level or fold size, or a toggle (a
    /// build doesn't sort those by owner; a patch does).
    All,
    /// The replies whose row read an input that moved, the prompts the
    /// pin left or took, and those whose badge changed.
    Some {
        reads: Reads,
        pin: Option<(&'a str, &'a str)>,
        badges: HashSet<&'a str>,
    },
}

impl<'a> Stale<'a> {
    fn between(old: Option<&'a Inputs>, new: &'a Inputs) -> Stale<'a> {
        let Some(old) = old else {
            return Stale::All;
        };
        let Some((mut reads, _)) = moved_options(&old.opts, &new.opts) else {
            return Stale::All;
        };
        if old.opts.toggled != new.opts.toggled
            || old.opts.opened_live != new.opts.opened_live
            || old.opts.search_closed != new.opts.search_closed
        {
            return Stale::All;
        }
        reads.disconnected = old.disconnected != new.disconnected;
        reads.pending_ask = old.pending_ask != new.pending_ask;
        let mut badges = HashSet::new();
        badge_moves(&old.goals, &new.goals, &mut badges);
        badge_moves(&old.suggested, &new.suggested, &mut badges);
        Stale::Some {
            reads,
            pin: (old.last_user != new.last_user)
                .then_some((old.last_user.as_str(), new.last_user.as_str())),
            badges,
        }
    }

    /// Whether `memo`'s row must be made again.
    fn covers(&self, memo: &Memo) -> bool {
        let Stale::Some { reads, pin, badges } = self else {
            return true;
        };
        let uuid = memo.message.uuid.as_str();
        match &memo.row {
            Some(Row::Assistant(_)) => memo.reads.meets(*reads),
            Some(Row::User(_)) => {
                pin.is_some_and(|(a, b)| uuid == a || uuid == b) || badges.contains(uuid)
            }
            _ => true,
        }
    }
}

/// Whose rows a toggle key ([`Toggle::key`], a card part's
/// `tool:{uuid}:{index}/…`, a preview's `preview:tool:…`, a found-files
/// list's `found:tool:…`) changes.
enum Owner<'a> {
    /// A message's: the uuids the key can name (a uuid may hold `:`, so
    /// each prefix of the key's rest that ends before a `:`).
    Message(Vec<&'a str>),
    /// A system entry's pill.
    Pill(&'a str),
}

/// The owner of `key`; `None` for a key of no known kind.
fn key_owner(key: &str) -> Option<Owner<'_>> {
    let key = key
        .strip_prefix("preview:")
        .or_else(|| key.strip_prefix("found:"))
        .unwrap_or(key);
    let (kind, rest) = key.split_once(':')?;
    match kind {
        "pill" => Some(Owner::Pill(rest)),
        "peer" => Some(Owner::Message(vec![rest])),
        "fold" | "thinking" | "tool" | "bash" => {
            let mut uuids: Vec<&str> = rest.match_indices(':').map(|(i, _)| &rest[..i]).collect();
            // A card's markdown folds under the card's key (`fold:tool:…`:
            // a plan, a subagent's text).
            if let Some(Owner::Message(inner)) = key_owner(rest) {
                uuids.extend(inner);
            }
            Some(Owner::Message(uuids))
        }
        _ => None,
    }
}

/// `DisplayMessage`'s `==` with [`block_eq`]. Every field is named, so a
/// field the client adds fails to compile here until it's compared.
fn message_eq(a: &DisplayMessage, b: &DisplayMessage) -> bool {
    let DisplayMessage {
        uuid,
        role,
        blocks,
        streaming,
        pending,
        parent_tool_use_id,
        folded_sdk_uuids,
        images,
        created_at,
        rate_limit_hit,
        opus_high_demand,
        aborted,
        error_tag,
        peer,
    } = a;
    *uuid == b.uuid
        && *role == b.role
        && *streaming == b.streaming
        && *pending == b.pending
        && *created_at == b.created_at
        && blocks.len() == b.blocks.len()
        && blocks.iter().zip(&b.blocks).all(|(x, y)| block_eq(x, y))
        && *parent_tool_use_id == b.parent_tool_use_id
        && *folded_sdk_uuids == b.folded_sdk_uuids
        && *images == b.images
        && *rate_limit_hit == b.rate_limit_hit
        && *opus_high_demand == b.opus_high_demand
        && *aborted == b.aborted
        && *error_tag == b.error_tag
        && *peer == b.peer
}

impl RowBuilder {
    pub fn build(&mut self, state: &ChatState, opts: &ViewOptions) -> Transcript {
        self.cursor = 0;
        self.memo_index = None;
        self.memo_next.clear();
        self.rebuilt = 0;
        let (out, last) = build(state, opts, self);
        self.cache = std::mem::take(&mut self.next);
        std::mem::swap(&mut self.memo, &mut self.memo_next);
        self.memo_next.clear();
        self.last = Some(last);
        out
    }

    /// Brings `t`, the transcript the last [`Self::build`] or update left
    /// (the caller's copy), up to date with `state`, told what changed
    /// since the state that read ([`TranscriptSource::read_since`]): the
    /// changed messages' rows are replaced in place when nothing the full
    /// walk decides can move, else `t` is rebuilt.
    ///
    /// [`TranscriptSource::read_since`]: crate::source::TranscriptSource::read_since
    pub fn update(
        &mut self,
        t: &mut Transcript,
        state: &ChatState,
        opts: &ViewOptions,
        changed: &Changed,
    ) -> Updated {
        match self.patch(t, state, opts, changed) {
            Some(updated) => updated,
            None => Updated::Built(std::mem::replace(t, self.build(state, opts))),
        }
    }

    /// Rows the last build or update made rather than kept.
    pub fn rebuilt(&self) -> usize {
        self.rebuilt
    }

    /// The folder row `uuid`'s file links resolve against as the last
    /// build or update left it (U21p11a, `linkCwds.get(m.uuid) ?? null`):
    /// `None` for the workspace root.
    pub fn link_cwd(&self, uuid: &str) -> Option<&str> {
        self.links.get(uuid).map(|c| &**c)
    }

    /// `t` brought up to `state` without a full build (U05d, U05w, U05x,
    /// U05y); `None` (and `t` as it was) when a full build must decide: a
    /// new level or fold size (every row reads them, [`moved_options`]),
    /// a transcript it didn't build or a placeholder, or a change it can't
    /// place (a message that moved, an edited prompt, a message appended
    /// before the end of the order or past "Beginning of conversation"'s
    /// 20).
    ///
    /// It rebuilds in place the rows of the edited replies, of the cards
    /// whose task, progress or subagent trail moved, of the messages a
    /// toggle names, of the prompt the pin leaves for an appended one, and
    /// those that read a session-wide input that moved (U05y: the replies
    /// whose [`Reads`] name it, the prompts whose badge changed, the
    /// working row when the stream drops or comes back); and splices in or
    /// out the rows of the appended messages (before the working row), of
    /// a reply that shows or hides, the pills of the messages whose system
    /// entries changed (or the rate-limit pills, for a new threshold), and
    /// the working row. At ultra-compact the runs an edit or an append
    /// touches are collapsed again first ([`Self::collapse`], U05x), so a
    /// reply that takes its run over hides the one before it.
    fn patch(
        &mut self,
        t: &mut Transcript,
        state: &ChatState,
        opts: &ViewOptions,
        changed: &Changed,
    ) -> Option<Updated> {
        let parts = match changed {
            Changed::Everything => return None,
            Changed::Nothing => Parts::default(),
            Changed::Messages(ix) => Parts {
                messages: ix.clone(),
                ..Parts::default()
            },
            Changed::Parts(p) => p.clone(),
        };
        let last = self.last.as_ref()?;
        let inputs = self.inputs.as_ref()?;
        // What new options move (U05y): a new level or fold size is a
        // build; the rest rebuilds the rows that read it, if any.
        let (mut reads, threshold_moved) = moved_options(&inputs.opts, opts)?;
        if last.rows != t.rows.len() {
            return None;
        }
        // The keys clicked or opened since (a streaming block's fold, a
        // card first seen running): only their owners' rows read them.
        let mut keys: Vec<&str> = Vec::new();
        for (old, new) in [
            (&inputs.opts.toggled, &opts.toggled),
            (&inputs.opts.opened_live, &opts.opened_live),
        ] {
            keys.extend(old.iter().filter(|k| !new.contains(*k)).map(String::as_str));
            keys.extend(new.iter().filter(|k| !old.contains(*k)).map(String::as_str));
        }
        let (old, new) = (&inputs.opts.search_closed, &opts.search_closed);
        keys.extend(
            old.keys()
                .filter(|k| !new.contains_key(*k))
                .map(String::as_str),
        );
        keys.extend(
            new.keys()
                .filter(|k| !old.contains_key(*k))
                .map(String::as_str),
        );
        let (old_len, new_len) = (last.pos_of.len(), state.messages.len());
        if t.placeholder != Placeholder::List {
            // A placeholder (`build`'s early return) leaves `inputs` as the
            // last list's, not what it was built from: a build, as cheap as
            // no message rows.
            return None;
        }
        let disconnected = state.stream_status == "reconnecting";
        let pending_ask = state
            .pending_asks
            .first()
            .and_then(|p| p.0.get("toolUseId"))
            .and_then(Value::as_str);
        // The session-wide inputs some rows read (U05y): the stream
        // dropping or coming back, another live question, the badges.
        reads.disconnected = disconnected != inputs.disconnected;
        reads.pending_ask = pending_ask != inputs.pending_ask.as_deref();
        let mut badges: HashSet<&str> = HashSet::new();
        badge_moves(&inputs.goals, &state.goal_uuids, &mut badges);
        badge_moves(&inputs.suggested, &state.suggested_uuids, &mut badges);
        // An append: after every message there was, in order.
        if parts.appended_from.unwrap_or(new_len) != old_len || new_len < old_len {
            return None;
        }
        let appended = &state.messages[old_len..];
        if !appended.is_empty() {
            let has_more_above = truthy(state.has_more_above.as_ref());
            let beginning = |n: usize| !has_more_above && n > 20;
            if old_len == 0 || beginning(old_len) != beginning(new_len) {
                return None;
            }
        }
        let mut tail = last.tail;
        for m in appended {
            let latest = tail.max_at;
            if tail.next(m.created_at) < latest {
                return None;
            }
        }
        // U21p11a: each row's folder. New markers, or a message one names
        // arriving, can move the rows already built: those are made again
        // in place.
        let relinked = state.cwd_markers != self.links.markers
            || (!appended.is_empty() && !state.cwd_markers.is_empty());
        let links = if relinked {
            let mut uuids = Vec::with_capacity(new_len);
            for memo in self.memo.iter().take(old_len) {
                uuids.push(memo.as_ref()?.message.uuid.as_str());
            }
            uuids.extend(appended.iter().map(|m| m.uuid.as_str()));
            Arc::new(LinkCwds::of(uuids, state))
        } else {
            self.links.clone()
        };
        // The appended prompts can take the pin.
        let real: Vec<bool> = appended
            .iter()
            .map(|m| is_real_user_display_message(m))
            .collect();
        let user = last
            .user
            .then(appended.iter().map(|m| &**m).zip(real.iter().copied()));
        let pin_moved = user.uuid() != last.user.uuid();
        // The row `t` holds for a position is the one its memo made.
        let in_t = |pos: usize, memo: &Memo| match (last.row_at.get(pos), &memo.row) {
            (Some(Some(r)), Some(Row::Assistant(a))) => {
                matches!(t.rows.get(*r), Some(Row::Assistant(b)) if Arc::ptr_eq(a, b))
            }
            (Some(Some(r)), Some(Row::User(a))) => {
                matches!(t.rows.get(*r), Some(Row::User(b)) if Arc::ptr_eq(a, b))
            }
            (Some(None), None) => true,
            _ => false,
        };
        // The edited messages, checked first (a refusal leaves everything
        // untouched): each rebuilds in place, shows or hides.
        let mut work: Vec<Work> = Vec::new();
        for &i in &parts.messages {
            let m = state.messages.get(i)?;
            let pos = *last.pos_of.get(i)?;
            let memo = self.memo.get(pos)?.as_ref()?;
            let old = &memo.message;
            // A prompt (edited, or a reply that became one, or the other
            // way round) is refused: it moves the pin and ends a run.
            let same_place = old.uuid == m.uuid
                && m.role == Role::Assistant
                && old.role == Role::Assistant
                && old.created_at.map(f64::to_bits) == m.created_at.map(f64::to_bits);
            if !same_place || !in_t(pos, memo) {
                return None;
            }
            if same_message(old, m) {
                continue;
            }
            work.push(Work {
                pos,
                message: m.clone(),
                kept: verbose::kept_if_shown(m, opts.verbose),
                real: None,
                shown: memo.row.is_some(),
            });
        }
        let mut appended_kept: Vec<Option<Vec<usize>>> = appended
            .iter()
            .map(|m| verbose::kept_if_shown(m, opts.verbose))
            .collect();
        if opts.verbose == Verbose::UltraCompact {
            self.collapse(&mut work, &mut appended_kept, appended, old_len, &in_t)?;
        }
        // The rows whose showing is settled: the edited replies, and the
        // ones ultra-compact's collapse shows or hides.
        let edited = work.len();
        let tasks = cards::task_index(state);
        // The messages a changed key can belong to, and the pills.
        let mut owners: HashSet<&str> = HashSet::new();
        let mut pill_keys: HashSet<&str> = HashSet::new();
        for key in &keys {
            match key_owner(key)? {
                Owner::Pill(uuid) => pill_keys.insert(uuid),
                Owner::Message(candidates) => {
                    owners.extend(candidates);
                    true
                }
            };
        }
        // The messages whose pills changed: an entry edited, appended or
        // toggled names the message it follows ("" for none).
        let anchors: HashSet<&str> = {
            let entries = &state.system_entries;
            let from = parts.entries_appended_from.unwrap_or(entries.len());
            if from > entries.len() || parts.entries.iter().any(|&k| k >= from) {
                return None;
            }
            let changed = parts.entries.iter().map(|&k| &entries[k]);
            // A pill clicked, or a rate-limit pill when its threshold
            // moved (U05y: whether it shows, `shouldShowRateLimitPill`).
            let toggled = entries.iter().filter(|e| {
                (!pill_keys.is_empty() && pill_keys.contains(e.uuid.as_str()))
                    || (threshold_moved && e.kind == SystemEntryKind::RateLimit)
            });
            changed
                .chain(&entries[from..])
                .chain(toggled)
                .map(|e| e.after_message_uuid.as_str())
                .collect()
        };
        // The pill runs to rebuild, by the position whose row they follow
        // (`None`: the unanchored run at the top); a message that shows
        // builds its own, one that hides takes its run along.
        let changes_shown = |pos: usize| {
            work[..edited]
                .iter()
                .any(|w| w.pos == pos && w.kept.is_some() != w.shown)
        };
        let mut runs: Vec<Option<usize>> = Vec::new();
        if anchors.contains("") {
            runs.push(None);
        }
        let old_pin = last.user.uuid();
        if parts.cards
            || pin_moved
            || !anchors.is_empty()
            || !owners.is_empty()
            || reads.any()
            || !badges.is_empty()
            || relinked
        {
            let mut more = Vec::new();
            for (pos, memo) in self.memo.iter().enumerate().take(old_len) {
                let memo = memo.as_ref()?;
                let Some(row) = &memo.row else { continue };
                let m = &memo.message;
                if anchors.contains(m.uuid.as_str()) && !changes_shown(pos) {
                    runs.push(Some(pos));
                }
                let pinned = pin_moved && matches!(row, Row::User(_)) && m.uuid == old_pin;
                let joined = parts.cards
                    && matches!(row, Row::Assistant(_))
                    && !joins_match(&memo.joins, m, &tasks, state);
                let clicked = owners.contains(m.uuid.as_str());
                // U05y: a reply that read an input that moved, a prompt
                // whose badge changed.
                let read = matches!(row, Row::Assistant(_)) && memo.reads.meets(reads);
                let badged = matches!(row, Row::User(_)) && badges.contains(m.uuid.as_str());
                // U21p11a: a row whose folder moved.
                let moved = relinked && row_link_cwd(Some(row)) != links.get(m.uuid.as_str());
                if (pinned || joined || clicked || read || badged || moved)
                    && !work[..edited].iter().any(|w| w.pos == pos)
                {
                    if !in_t(pos, memo) {
                        return None;
                    }
                    more.push(Work {
                        pos,
                        message: m.clone(),
                        kept: Some(memo.kept.clone()),
                        real: Some(memo.real),
                        shown: true,
                    });
                }
            }
            work.extend(more);
        }
        let working = state.pending && state.pending_asks.is_empty();
        let was_working = matches!(t.rows.last(), Some(Row::Working { .. }));

        // Build: the rows in place first, then the splices' rows.
        self.rebuilt = 0;
        let last_user = user.uuid().to_owned();
        let ctx = cards::Ctx::new(opts, state, &tasks, disconnected, pending_ask, &links);
        let mut last = self.last.take()?;
        let pills = |b: &mut RowBuilder, anchor: &str, out: &mut Vec<Row>| {
            for e in &state.system_entries {
                if e.after_message_uuid == anchor
                    && !verbose::is_system_entry_hidden(e.kind, opts.verbose)
                    && let Some(pill) = system_row(e, state, opts, b)
                {
                    out.push(Row::System(pill));
                }
            }
        };
        // The splices, by the index they start at in the old rows: a reply
        // that hides, the tail (the appended rows, the working row), a
        // reply that shows (before the next shown message's row, or the
        // tail), a pill run.
        let tail_at = t.rows.len() - usize::from(was_working);
        let mut ops: Vec<Op> = Vec::new();
        let mut replaced = Vec::with_capacity(work.len());
        for w in work {
            let m = &w.message;
            let (row, reads) = match &w.kept {
                Some(kept) => {
                    let (row, reads) = message_row(m, kept, &last_user, &ctx, self);
                    (Some(row), reads)
                }
                None => (None, Reads::default()),
            };
            match (&row, last.row_at[w.pos]) {
                (Some(row), Some(r)) => {
                    t.rows[r] = row.clone();
                    replaced.push(w.pos);
                }
                (None, Some(r)) => ops.push(Op {
                    at: r,
                    kind: OpKind::Hide(w.pos),
                }),
                (Some(row), None) => {
                    // Its group goes where the next shown group starts.
                    let at = last.row_at[w.pos + 1..]
                        .iter()
                        .find_map(|r| *r)
                        .unwrap_or(tail_at);
                    let mut rows = vec![row.clone()];
                    pills(self, &m.uuid, &mut rows);
                    ops.push(Op {
                        at,
                        kind: OpKind::Show(w.pos, rows),
                    });
                }
                (None, None) => {}
            }
            self.rebuilt += usize::from(row.is_some());
            self.memo[w.pos] = Some(Box::new(Memo {
                real: w.real.unwrap_or_else(|| is_real_user_display_message(m)),
                kept: w.kept.unwrap_or_default(),
                joins: if m.role == Role::Assistant {
                    joins_of(m, &tasks, state)
                } else {
                    Vec::new()
                },
                message: w.message,
                reads,
                row,
            }));
        }
        let mut added = Vec::new();
        let mut placed = Vec::new();
        for (j, m) in appended.iter().enumerate() {
            let kept = appended_kept[j].take();
            let (row, reads) = match &kept {
                Some(kept) => {
                    let (row, reads) = message_row(m, kept, &last_user, &ctx, self);
                    (Some(row), reads)
                }
                None => (None, Reads::default()),
            };
            last.pos_of.push(old_len + j);
            last.row_at.push(None);
            if let Some(row) = &row {
                self.rebuilt += 1;
                placed.push((old_len + j, added.len()));
                added.push(row.clone());
                pills(self, &m.uuid, &mut added);
            }
            self.memo.push(Some(Box::new(Memo {
                message: m.clone(),
                real: real[j],
                kept: kept.unwrap_or_default(),
                joins: if m.role == Role::Assistant {
                    joins_of(m, &tasks, state)
                } else {
                    Vec::new()
                },
                reads,
                row,
            })));
        }
        if working && !was_working {
            added.push(Row::Working { disconnected });
        }
        if !added.is_empty() || (was_working && !working) {
            ops.push(Op {
                at: tail_at,
                kind: OpKind::Tail {
                    rows: added,
                    remove_working: was_working && !working,
                    placed,
                },
            });
        }
        for pos in runs {
            let (at, anchor) = match pos {
                None => {
                    let top = matches!(t.rows.first(), Some(Row::Older { .. } | Row::Beginning));
                    (usize::from(top), None)
                }
                Some(pos) => (
                    last.row_at[pos]? + 1,
                    self.memo[pos].as_ref().map(|m| m.message.clone()),
                ),
            };
            let mut rows = Vec::new();
            pills(self, anchor.as_ref().map_or("", |m| &m.uuid), &mut rows);
            ops.push(Op {
                at,
                kind: OpKind::Run(rows),
            });
        }
        // Bottom up, so each op's index is still the old rows'; at one
        // index, the rows end up in order: a hidden group goes first, then
        // the tail, the groups that show (the later first) and the run
        // before them all.
        ops.sort_by(|a, b| b.at.cmp(&a.at).then(a.kind.rank().cmp(&b.kind.rank())));
        let mut splices = Vec::with_capacity(ops.len());
        for op in ops {
            let at = op.at;
            let system_from = |t: &Transcript, from: usize| {
                t.rows[from.min(t.rows.len())..]
                    .iter()
                    .take_while(|r| matches!(r, Row::System(_)))
                    .count()
            };
            let (removed, rows, mine) = match op.kind {
                OpKind::Hide(pos) => {
                    last.row_at[pos] = None;
                    (1 + system_from(t, at + 1), Vec::new(), Vec::new())
                }
                OpKind::Tail {
                    rows,
                    remove_working,
                    placed,
                } => (usize::from(remove_working), rows, placed),
                OpKind::Show(pos, rows) => (0, rows, vec![(pos, 0)]),
                OpKind::Run(rows) => (system_from(t, at), rows, Vec::new()),
            };
            let delta = rows.len() as isize - removed as isize;
            splices.push(Splice {
                at,
                removed,
                inserted: rows.len(),
            });
            t.rows.splice(at..at + removed, rows);
            if delta != 0 {
                for r in last.row_at.iter_mut().flatten() {
                    if *r >= at + removed {
                        *r = r.checked_add_signed(delta)?;
                    }
                }
            }
            for (pos, offset) in mine {
                last.row_at[pos] = Some(at + offset);
            }
        }
        let mut replaced: Vec<usize> = replaced.iter().filter_map(|&p| last.row_at[p]).collect();
        // The working row that stays, when the stream dropped or came back
        // (U05y: `WorkingRow`'s `useStreamDisconnected`).
        if working && was_working && reads.disconnected {
            let at = t.rows.len() - 1;
            t.rows[at] = Row::Working { disconnected };
            replaced.push(at);
        }
        let structural = !splices.is_empty() || pin_moved || t.replaying != state.replaying;
        t.replaying = state.replaying;
        t.last_user_uuid.clone_from(&last_user);
        last.rows = t.rows.len();
        last.tail = tail;
        last.user = user;
        self.last = Some(last);
        self.links = links;
        if let Some(inputs) = self.inputs.as_mut() {
            inputs.last_user = last_user;
            if inputs.opts != *opts {
                inputs.opts.clone_from(opts);
            }
            if inputs.goals != state.goal_uuids {
                inputs.goals.clone_from(&state.goal_uuids);
            }
            if inputs.suggested != state.suggested_uuids {
                inputs.suggested.clone_from(&state.suggested_uuids);
            }
            if inputs.pending_ask.as_deref() != pending_ask {
                inputs.pending_ask = pending_ask.map(str::to_owned);
            }
            inputs.disconnected = disconnected;
        }
        // The texts the patch kept or made join the cache (the next full
        // build drops the ones nothing reads).
        let next = std::mem::take(&mut self.next);
        self.cache.extend(next);
        Some(if structural {
            Updated::Spliced {
                rows: replaced,
                splices,
            }
        } else {
            Updated::Rows(replaced)
        })
    }

    /// Ultra-compact's run collapse, again over the runs a patch touches
    /// (U05x). `collapseTurnsToLastAssistant` (`lib/shared/verbose.ts:158`)
    /// keeps every prompt and, of each run of replies between two prompts,
    /// only the last one left with a block after the level's filter
    /// (`filterMessagesByVerbose`, `verbose.ts:126-149`). A patch never
    /// edits, adds before the end or moves a prompt, so an edited reply or
    /// an appended message changes which reply shows only inside its own
    /// run, however far back that run starts: those runs are collapsed
    /// again, and every other run keeps the reply it shows.
    ///
    /// `work` comes in holding the edited replies, each with the blocks it
    /// keeps before the collapse, and `appended_kept` the appended
    /// messages'; each reply that isn't its run's last loses its blocks
    /// (it hides), and the run's reply that stops or starts showing joins
    /// `work`. Positions `old_len..` are the appended messages, in order.
    /// `None` when a position has no memo or its row isn't the one the
    /// transcript holds (`in_t`).
    fn collapse(
        &self,
        work: &mut Vec<Work>,
        appended_kept: &mut [Option<Vec<usize>>],
        appended: &[Arc<DisplayMessage>],
        old_len: usize,
        in_t: &dyn Fn(usize, &Memo) -> bool,
    ) -> Option<()> {
        let level = Verbose::UltraCompact;
        let new_len = old_len + appended.len();
        let memo = |pos: usize| self.memo.get(pos).and_then(|m| m.as_deref());
        // `m.role === "user"` (`verbose.ts:162`): a run's ends.
        let prompt = |pos: usize| -> Option<bool> {
            let role = match pos.checked_sub(old_len) {
                None => memo(pos)?.message.role,
                Some(j) => appended.get(j)?.role,
            };
            Some(role == Role::User)
        };
        let start_of = |mut pos: usize| -> Option<usize> {
            while pos > 0 && !prompt(pos - 1)? {
                pos -= 1;
            }
            Some(pos)
        };
        let end_of = |mut pos: usize| -> Option<usize> {
            while pos < new_len && !prompt(pos)? {
                pos += 1;
            }
            Some(pos)
        };
        let edited = work.len();
        let is_edited = |work: &[Work], pos: usize| work[..edited].iter().any(|w| w.pos == pos);
        // The runs, as position ranges: each edited reply's, and from the
        // run the appended messages continue on to the end (an appended
        // prompt ends one and starts the next).
        let mut runs = Vec::new();
        for w in &work[..edited] {
            let a = start_of(w.pos)?;
            runs.push((a, end_of(a)?));
        }
        if !appended.is_empty() {
            let mut a = start_of(old_len)?;
            loop {
                let b = end_of(a)?;
                runs.push((a, b));
                if b >= new_len {
                    break;
                }
                a = b + 1;
            }
        }
        runs.sort_unstable();
        runs.dedup();
        for (a, b) in runs {
            // `lastAssistant = m` (`verbose.ts:172`): the last reply the
            // level's filter left shows.
            let mut shows = None;
            for pos in (a..b).rev() {
                let kept = match pos.checked_sub(old_len) {
                    Some(j) => appended_kept[j].is_some(),
                    None => match work[..edited].iter().find(|w| w.pos == pos) {
                        Some(w) => w.kept.is_some(),
                        None => verbose::kept_if_shown(&memo(pos)?.message, level).is_some(),
                    },
                };
                if kept {
                    shows = Some(pos);
                    break;
                }
            }
            // The one that showed: the run's only reply with a row.
            let mut showed = None;
            for pos in (a..b.min(old_len)).rev() {
                if memo(pos)?.row.is_some() {
                    showed = Some(pos);
                    break;
                }
            }
            // The run's other replies hide.
            for w in work[..edited].iter_mut() {
                if (a..b).contains(&w.pos) && Some(w.pos) != shows {
                    w.kept = None;
                }
            }
            for pos in a.max(old_len)..b {
                if Some(pos) != shows {
                    appended_kept[pos - old_len] = None;
                }
            }
            if showed == shows {
                continue;
            }
            if let Some(pos) = showed.filter(|&p| !is_edited(work, p)) {
                let m = memo(pos)?;
                if !in_t(pos, m) {
                    return None;
                }
                work.push(Work {
                    pos,
                    message: m.message.clone(),
                    kept: None,
                    real: Some(m.real),
                    shown: true,
                });
            }
            if let Some(pos) = shows.filter(|&p| p < old_len && !is_edited(work, p)) {
                let m = memo(pos)?;
                if !in_t(pos, m) {
                    return None;
                }
                work.push(Work {
                    pos,
                    message: m.message.clone(),
                    kept: verbose::kept_if_shown(&m.message, level),
                    real: Some(m.real),
                    shown: false,
                });
            }
        }
        Some(())
    }

    /// Takes the last build's memo of `uuid`: the next one in order when it
    /// matches (nothing moved), else by lookup.
    fn take_memo(&mut self, uuid: &str) -> Option<Box<Memo>> {
        if let Some(slot) = self.memo.get_mut(self.cursor)
            && slot.as_ref().is_some_and(|m| m.message.uuid == uuid)
        {
            self.cursor += 1;
            return slot.take();
        }
        let memo = &self.memo;
        let index = self.memo_index.get_or_insert_with(|| {
            memo.iter()
                .enumerate()
                .filter_map(|(i, m)| m.as_ref().map(|m| (m.message.uuid.clone(), i)))
                .collect()
        });
        let i = *index.get(uuid)?;
        self.cursor = i + 1;
        self.memo[i].take()
    }

    /// `text` as an `Arc` keyed `key`, the last build's when it's the same.
    pub(crate) fn text(&mut self, key: String, text: &str) -> Arc<str> {
        let arc = match self.cache.remove(&key) {
            Some(a) if &*a == text => a,
            _ => Arc::from(text),
        };
        self.next.insert(key, arc.clone());
        arc
    }
}

/// The transcript's rows (see the module docs).
pub fn rows(state: &ChatState, opts: &ViewOptions) -> Transcript {
    RowBuilder::default().build(state, opts)
}

/// `sortMessagesByChronology` as an order of indices: a stable sort by
/// `createdAt`, a message without one taking the last time before it.
fn chronological(messages: &[Arc<DisplayMessage>]) -> (Vec<usize>, Tail) {
    let mut tail = Tail::START;
    let at: Vec<f64> = messages.iter().map(|m| tail.next(m.created_at)).collect();
    let mut order: Vec<usize> = (0..messages.len()).collect();
    order.sort_by(|&a, &b| {
        at[a]
            .partial_cmp(&at[b])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.cmp(&b))
    });
    (order, tail)
}

/// `lastUserUuid`: the real prompt with the latest `createdAt` (ties go to
/// the later one), else the last real prompt.
fn last_user_uuid(messages: &[&DisplayMessage], real: &[bool]) -> LastUser {
    let mut best = "";
    let mut best_at = f64::NEG_INFINITY;
    let mut fallback = "";
    for (m, &real) in messages.iter().zip(real) {
        if !real {
            continue;
        }
        fallback = &m.uuid;
        if let Some(at) = m.created_at
            && at >= best_at
        {
            best_at = at;
            best = &m.uuid;
        }
    }
    LastUser {
        best: best.to_owned(),
        best_at,
        fallback: fallback.to_owned(),
    }
}

/// The transcript, and its layout over the messages (each one's
/// chronological position, each position's row).
fn build(state: &ChatState, opts: &ViewOptions, b: &mut RowBuilder) -> (Transcript, Last) {
    let (order, tail) = chronological(&state.messages);
    let mut pos_of = vec![0; order.len()];
    for (pos, &i) in order.iter().enumerate() {
        pos_of[i] = pos;
    }
    let mut row_at = vec![None; order.len()];
    let arcs: Vec<&Arc<DisplayMessage>> = order.iter().map(|&i| &state.messages[i]).collect();
    let messages: Vec<&DisplayMessage> = arcs.iter().map(|m| &***m).collect();
    // U21p11a: each row's folder, over the messages in the hook's order.
    let links = Arc::new(LinkCwds::of(
        messages.iter().map(|m| m.uuid.as_str()),
        state,
    ));
    // What's unchanged since the last build.
    let mut memos: Vec<Option<Box<Memo>>> = arcs
        .iter()
        .map(|m| {
            b.take_memo(&m.uuid)
                .filter(|memo| same_message(&memo.message, m))
        })
        .collect();
    let real: Vec<bool> = messages
        .iter()
        .zip(&memos)
        .map(|(m, memo)| match memo {
            Some(memo) => memo.real,
            None => is_real_user_display_message(m),
        })
        .collect();
    let disconnected = state.stream_status == "reconnecting";
    let has_more_above = truthy(state.has_more_above.as_ref());
    let user = last_user_uuid(&messages, &real);
    let last_user = user.uuid().to_owned();
    // `groupSystemEntries` over the entries the level keeps.
    let mut grouped: HashMap<&str, Vec<&SystemEntry>> = HashMap::new();
    for e in &state.system_entries {
        if !verbose::is_system_entry_hidden(e.kind, opts.verbose) {
            grouped
                .entry(e.after_message_uuid.as_str())
                .or_default()
                .push(e);
        }
    }
    let pills = |b: &mut RowBuilder, anchor: &str, out: &mut Vec<Row>| {
        for e in grouped.get(anchor).into_iter().flatten() {
            if let Some(pill) = system_row(e, state, opts, b) {
                out.push(Row::System(pill));
            }
        }
    };
    let mut rows = Vec::new();
    let placeholder = if !messages.is_empty() || has_more_above {
        Placeholder::List
    } else if opts.catching_up || state.catching_up {
        Placeholder::CatchingUp { disconnected }
    } else {
        Placeholder::Splash
    };
    if placeholder != Placeholder::List {
        b.links = links;
        pills(b, "", &mut rows);
        let t = Transcript {
            placeholder,
            rows,
            last_user_uuid: last_user,
            replaying: state.replaying,
        };
        // No message rows: a patch has nothing to place.
        let last = Last {
            rows: t.rows.len(),
            pos_of: Vec::new(),
            row_at: Vec::new(),
            tail,
            user,
        };
        return (t, last);
    }
    if has_more_above {
        rows.push(Row::Older {
            loading: state.loading_older,
        });
    } else if messages.len() > 20 {
        rows.push(Row::Beginning);
    }
    pills(b, "", &mut rows);
    let pending_ask = state
        .pending_asks
        .first()
        .and_then(|p| p.0.get("toolUseId"))
        .and_then(Value::as_str);
    let inputs = Inputs {
        opts: opts.clone(),
        last_user: last_user.clone(),
        goals: state.goal_uuids.clone(),
        suggested: state.suggested_uuids.clone(),
        pending_ask: pending_ask.map(str::to_owned),
        disconnected,
    };
    // The kept rows that read an input that moved are made again (U05y).
    let old_inputs = b.inputs.take();
    let stale = Stale::between(old_inputs.as_ref(), &inputs);
    let tasks = cards::task_index(state);
    let ctx = cards::Ctx::new(opts, state, &tasks, disconnected, pending_ask, &links);
    let mut visible = verbose::visible_messages(&messages, opts.verbose)
        .into_iter()
        .peekable();
    for (i, m) in messages.iter().enumerate() {
        let kept = match visible.peek() {
            Some((v, _)) if *v == i => visible.next().map(|(_, kept)| kept),
            _ => None,
        };
        let memo = memos[i].take();
        let memo = match (memo, kept) {
            // Hidden by the level: no row, but the message stays memoized.
            (Some(mut memo), None) => {
                memo.row = None;
                memo
            }
            (Some(memo), Some(kept))
                if !stale.covers(&memo)
                    && memo.row.is_some()
                    && memo.kept == kept
                    && joins_match(&memo.joins, m, &tasks, state)
                    && row_link_cwd(memo.row.as_ref()) == links.get(&m.uuid) =>
            {
                memo
            }
            (_, kept) => {
                b.rebuilt += usize::from(kept.is_some());
                let (row, reads) = match &kept {
                    Some(kept) => {
                        let (row, reads) = message_row(m, kept, &last_user, &ctx, b);
                        (Some(row), reads)
                    }
                    None => (None, Reads::default()),
                };
                Box::new(Memo {
                    message: arcs[i].clone(),
                    real: real[i],
                    kept: kept.unwrap_or_default(),
                    joins: if m.role == Role::Assistant {
                        joins_of(m, &tasks, state)
                    } else {
                        Vec::new()
                    },
                    reads,
                    row,
                })
            }
        };
        if let Some(row) = &memo.row {
            row_at[i] = Some(rows.len());
            rows.push(row.clone());
            if !grouped.is_empty() {
                pills(b, &m.uuid, &mut rows);
            }
        }
        b.memo_next.push(Some(memo));
    }
    drop(stale);
    b.inputs = Some(inputs);
    b.links = links;
    // The working row closes the last turn (or stands alone with no turn),
    // and hides while a question waits: the agent is blocked on the user.
    if state.pending && state.pending_asks.is_empty() {
        rows.push(Row::Working { disconnected });
    }
    let t = Transcript {
        placeholder,
        rows,
        last_user_uuid: last_user,
        replaying: state.replaying,
    };
    let last = Last {
        rows: t.rows.len(),
        pos_of,
        row_at,
        tail,
        user,
    };
    (t, last)
}

fn toggled(opts: &ViewOptions, t: Toggle) -> bool {
    opts.toggled.contains(&t.key())
}

/// The fold of `text`; a `plain` one (shown as text, not markdown) keeps
/// its cut as is, with no code fence to close.
fn fold(
    opts: &ViewOptions,
    uuid: &str,
    index: usize,
    text: &str,
    (streaming, plain): (bool, bool),
    b: &mut RowBuilder,
) -> Fold {
    if streaming {
        return Fold::Whole;
    }
    let Some((shown, cut)) = text::fold_head(text, opts.fold_bytes, plain) else {
        return Fold::Whole;
    };
    if toggled(opts, Toggle::Fold(uuid.to_owned(), index)) {
        return Fold::Expanded;
    }
    Fold::Folded {
        shown: b.text(format!("fold:{uuid}:{index}"), &shown),
        hidden_bytes: text.len() - cut,
    }
}

/// `m`'s row from its kept blocks, and the session-wide inputs it read
/// (U05y: a prompt's are its badges and the pin, by uuid, so none).
fn message_row(
    m: &DisplayMessage,
    kept: &[usize],
    last_user: &str,
    ctx: &cards::Ctx,
    b: &mut RowBuilder,
) -> (Row, Reads) {
    // U21p11a: the row's folder, which its cards' paths read as they build.
    ctx.enter_row(&m.uuid);
    if m.role == Role::User {
        let mut row = user_row(m, last_user, ctx.state, ctx.opts, b);
        row.link_cwd = ctx.link_cwd().cloned();
        return (Row::User(Arc::new(row)), Reads::default());
    }
    ctx.reads.set(Reads::default());
    let row = Row::Assistant(Arc::new(assistant_row(m, kept, ctx, b)));
    (row, ctx.reads.take())
}

fn user_row(
    m: &DisplayMessage,
    last_user: &str,
    state: &ChatState,
    opts: &ViewOptions,
    b: &mut RowBuilder,
) -> UserRow {
    // `message.blocks.map(b => b.kind === "text" ? b.text : "").join("")`.
    let text: String = m.blocks.iter().filter_map(DisplayBlock::as_text).collect();
    let segments = text::bash_segments(&text);
    let has_bash = segments.iter().any(|s| matches!(s, Segment::Bash { .. }));
    let pure_bash = has_bash && segments.iter().all(|s| matches!(s, Segment::Bash { .. }));
    let bash_io_only = crate::scroll_gate::is_bash_io_only(&segments);
    let peer = m.peer.as_ref().filter(|_| !pure_bash).map(|p| {
        let label = p.name.clone().unwrap_or_else(|| p.from.clone());
        let open = toggled(opts, Toggle::Peer(m.uuid.clone()));
        PeerRow {
            preview: text::peer_preview(&label, &text),
            open,
            label,
            from: p.from.clone(),
            pid: p.pid,
            msg_id: p.msg_id.clone(),
            body: text.clone(),
        }
    });
    let show_body = peer.as_ref().is_none_or(|p| p.open);
    let images: &[claudius_client::AttachedImage] = m.images.as_deref().unwrap_or_default();
    let inline = |seg: &str, b: &mut RowBuilder, n: usize| -> UserSegment {
        // `InlineUserText` (`UserMessage.tsx:240-334`): a token naming an
        // attached image makes the thumbnail branch.
        if let Some(parts) = image_parts(seg, images, &m.uuid, n, b) {
            return UserSegment::Images { parts };
        }
        if seg.is_empty() {
            return UserSegment::Plain {
                text: b.text(format!("u:{}:{n}", m.uuid), seg),
            };
        }
        // `Markdown.tsx:512-545`: the depth and cost checks read the raw text;
        // the pre-passes run before remark (here, before `user_markdown`).
        let prepared = prepass::prepare(seg, true, false);
        if prepared.plain {
            let fold = fold(opts, &m.uuid, n, seg, (false, true), b);
            return UserSegment::Markdown {
                text: b.text(format!("u:{}:{n}", m.uuid), seg),
                fold,
                too_deep: true,
            };
        }
        let md = text::user_markdown(&prepared.text);
        let fold = fold(opts, &m.uuid, n, &md, (false, false), b);
        UserSegment::Markdown {
            text: b.text(format!("u:{}:{n}", m.uuid), &md),
            fold,
            too_deep: false,
        }
    };
    let mut body = Vec::new();
    if show_body {
        if has_bash {
            for (n, seg) in segments.into_iter().enumerate() {
                body.push(match seg {
                    Segment::Text(t) => inline(&t, b, n),
                    Segment::Bash {
                        command,
                        stdout,
                        stderr,
                    } => UserSegment::Bash {
                        command,
                        stdout,
                        stderr,
                        open: !toggled(opts, Toggle::Bash(m.uuid.clone(), n)),
                    },
                });
            }
        } else {
            body.push(inline(&text, b, 0));
        }
    }
    let goal = state.goal_uuids.contains(&m.uuid);
    UserRow {
        uuid: m.uuid.clone(),
        pending: m.pending == Some(true),
        created_at: m.created_at.filter(|t| t.is_finite()),
        pinned: m.uuid == last_user,
        peer,
        goal_badge: goal && !pure_bash,
        suggested_badge: state.suggested_uuids.contains(&m.uuid) && !goal && !pure_bash,
        body,
        // `showBody && (stamp || onRewind || sessionId || …)`: `onRewind`
        // is always there.
        footer: show_body,
        pure_bash,
        bash_io_only,
        copy: (!text.is_empty() && !pure_bash).then(|| b.text(format!("uc:{}", m.uuid), &text)),
        actions: !pure_bash && m.pending != Some(true),
        link_cwd: None,
    }
}

/// `InlineUserText`'s split of `seg` around its `[Image #N]` tokens
/// (`TOKEN_RE`): `None` when no token names an attached image (the
/// markdown branch); a token whose ordinal isn't attached stays text.
fn image_parts(
    seg: &str,
    images: &[claudius_client::AttachedImage],
    uuid: &str,
    n: usize,
    b: &mut RowBuilder,
) -> Option<Vec<InlinePart>> {
    let mut parts = Vec::new();
    let mut cursor = 0;
    for (start, end, ord) in text::image_token_spans(seg) {
        // `byOrdinal`: a later image with the same ordinal wins.
        let Some(img) = images.iter().rev().find(|i| i.ordinal == ord) else {
            continue;
        };
        if start > cursor {
            let k = parts.len();
            parts.push(InlinePart::Text(
                b.text(format!("ut:{uuid}:{n}:{k}"), &seg[cursor..start]),
            ));
        }
        let k = parts.len();
        parts.push(InlinePart::Image(Thumb {
            ordinal: ord,
            media_type: img.media_type.clone(),
            data: b.text(format!("ui:{uuid}:{n}:{k}"), &img.data),
        }));
        cursor = end;
    }
    if parts.is_empty() {
        return None;
    }
    if cursor < seg.len() {
        let k = parts.len();
        parts.push(InlinePart::Text(
            b.text(format!("ut:{uuid}:{n}:{k}"), &seg[cursor..]),
        ));
    }
    Some(parts)
}

fn assistant_row(
    m: &DisplayMessage,
    kept: &[usize],
    ctx: &cards::Ctx,
    b: &mut RowBuilder,
) -> AssistantRow {
    let (opts, expand_all) = (ctx.opts, ctx.expand_all);
    let streaming = m.streaming == Some(true);
    let mut blocks = Vec::new();
    for &index in kept {
        let block = &m.blocks[index];
        match block {
            DisplayBlock::Text { text } => {
                // `Markdown.tsx:512-545`: past the depth or cost cap the raw
                // text shows plain; else the lone-backslash, math,
                // literal-underscore (CC 2.1.346), and single-tilde (CC 2.1.329)
                // passes run in order.
                let prepass::Prepared {
                    text: shown,
                    plain: plain_fallback,
                    math,
                } = prepass::prepare(text, false, true);
                blocks.push(AssistantBlock::Text {
                    index,
                    fold: fold(opts, &m.uuid, index, &shown, (streaming, plain_fallback), b),
                    text: b.text(format!("t:{}:{index}", m.uuid), &shown),
                    too_deep: plain_fallback,
                    math,
                })
            }
            DisplayBlock::Thinking { text, redacted } => {
                let (label, body) =
                    cards::thinking_parts(text, *redacted == Some(true), streaming, || {
                        b.text(format!("k:{}:{index}", m.uuid), text)
                    });
                let open = expand_all != toggled(opts, Toggle::Thinking(m.uuid.clone(), index));
                blocks.push(AssistantBlock::Thinking {
                    index,
                    label,
                    open,
                    body,
                });
            }
            DisplayBlock::ToolUse {
                id,
                name,
                input,
                result,
                started_at,
            } => {
                // The live AskUserQuestion's row merges into the inline
                // question form (U08), so it hides while the ask is live.
                if name == "AskUserQuestion" && ctx.pending_ask() == Some(id.as_str()) {
                    continue;
                }
                let key = Toggle::Tool(m.uuid.clone(), index).key();
                blocks.push(AssistantBlock::Tool(Box::new(ToolRow {
                    index,
                    id: id.clone(),
                    name: name.clone(),
                    card: cards::card(ctx, b, key, id, name, input, result.as_ref(), *started_at),
                })));
            }
        }
    }
    AssistantRow {
        uuid: m.uuid.clone(),
        streaming_live: streaming && !ctx.disconnected(),
        aborted: m.aborted == Some(true),
        error_label: m
            .error_tag
            .as_ref()
            .filter(|t| !t.is_empty())
            .map(|t| format!("Error · {}", t.replace('_', " "))),
        error_title: m
            .error_tag
            .as_ref()
            .filter(|t| !t.is_empty())
            .map(|t| format!("The model turn ended with an error: {t}")),
        created_at: m.created_at.filter(|t| t.is_finite()),
        blocks,
        rate_limit_hit: m.rate_limit_hit.clone().map(Box::new),
        opus_high_demand: m.opus_high_demand == Some(true),
        link_cwd: ctx.link_cwd().cloned(),
    }
}

/// `KIND_META`: each kind's icon and tone.
fn kind_meta(kind: SystemEntryKind) -> (IconRef, Tone) {
    use SystemEntryKind as K;
    match kind {
        K::Init => ("Cpu", Tone::Emerald),
        K::HookStarted => ("Webhook", Tone::Sky),
        K::HookResponse => ("CheckCircle2", Tone::Sky),
        K::Status => ("Clock", Tone::Amber),
        K::CompactBoundary => ("GitMerge", Tone::Violet),
        K::RateLimit | K::ApiRetry => ("AlertTriangle", Tone::Amber),
        K::PermissionDenied => ("ShieldAlert", Tone::Red),
        K::ModelFallback => ("Cpu", Tone::Amber),
        K::SystemReminder | K::Notification => ("Bell", Tone::Muted),
        K::ConversationReset => ("Eraser", Tone::Violet),
        K::ModelRefusal => ("ShieldAlert", Tone::Red),
        K::Info => ("Info", Tone::Muted),
    }
}

/// What "Edit & retry" loads into the composer: the user message `uuid`, its
/// text blocks joined and trimmed, with its pictures, or the slash command
/// whose line it is (GF720; the TS takes the text only, and no command).
/// `None` when there is no such prompt, or it is empty.
pub fn refused_prompt(state: &ChatState, uuid: &str) -> Option<(String, Vec<AttachedImage>)> {
    let sent = (state.messages.iter()).find(|m| m.uuid == uuid && m.role == Role::User);
    if let Some(m) = sent {
        let text: String = m.blocks.iter().filter_map(DisplayBlock::as_text).collect();
        let text = claudius_agent::js::trim(&text).to_owned();
        let images = m.images.clone().unwrap_or_default();
        return (!text.is_empty() || !images.is_empty()).then_some((text, images));
    }
    let ran = state.system_entries.iter().find(|e| e.uuid == uuid)?;
    let command = ran.label.strip_prefix("Ran ")?;
    command
        .starts_with('/')
        .then(|| (command.to_owned(), Vec::new()))
}

/// `SystemPill`'s branches, in its order.
fn system_row(
    e: &SystemEntry,
    state: &ChatState,
    opts: &ViewOptions,
    b: &mut RowBuilder,
) -> Option<SystemRow> {
    use SystemEntryKind as K;
    let (icon, base_tone) = kind_meta(e.kind);
    let expanded = toggled(opts, Toggle::Pill(e.uuid.clone()));
    let detail = e.detail.clone().filter(|d| !d.is_empty());
    // `CompactBoundaryDivider` (`SystemPill.tsx:381-385`): a non-empty
    // summary, its tools tag split out.
    let summary = (e.kind == K::CompactBoundary)
        .then_some(e.compact_summary.as_deref())
        .flatten()
        .filter(|s| !s.is_empty())
        .map(prepass::split_compact_summary_tools);
    let pill = match e.kind {
        K::CompactBoundary => Pill::Compaction {
            label: e.label.clone(),
            stats: e.compact_stats.as_ref().and_then(text::compact_stats),
            detail,
            summary: summary
                .as_ref()
                .map(|s| b.text(format!("cs:{}", e.uuid), &s.body)),
            tools: summary.map(|s| s.tools).unwrap_or_default(),
            expanded,
            earlier_saved_in: state
                .transcript_path
                .clone()
                .filter(|p| !p.is_empty() && e.after_message_uuid.is_empty()),
        },
        K::ConversationReset => Pill::Reset {
            label: e.label.clone(),
            detail,
            at_ms: e
                .ts
                .as_deref()
                .and_then(claudius_core::js_date::date_parse)
                .map(|t| t as f64),
        },
        K::RateLimit if e.rate_limit.is_some() => {
            let info = e.rate_limit.as_ref()?;
            let status = info.status.as_deref().unwrap_or("allowed");
            // `shouldShowRateLimitPill`: a rejection always shows; a
            // warning shows from the threshold up.
            let shows = status == "rejected"
                || match info.utilization {
                    Some(u) => u * 100.0 >= opts.rate_limit_warning_pct,
                    None => opts.rate_limit_warning_pct <= 0.0,
                };
            if !shows {
                return None;
            }
            // CC 2.1.334 (`28bc9da5`): Pro and Enterprise call `seven_day_sonnet`
            // "Weekly limit" rather than "Weekly Sonnet limit".
            let tier = rate_limit::rate_limit_tier_label(
                info.rate_limit_type.as_deref(),
                opts.levers.subscription_type.as_deref(),
                true,
            )
            .unwrap_or("limit");
            let pct = info.utilization.map(rate_limit_pct);
            let headline = match (status, pct) {
                ("rejected", _) => format!("You've hit your {tier}"),
                ("allowed_warning", Some(p)) => format!("You've used {p}% of your {tier}"),
                _ => format!("Approaching {tier}"),
            };
            let resets_at = rate_limit::live_reset(info);
            Pill::RateLimit {
                headline,
                tone: match status {
                    "rejected" => RateTone::Rejected,
                    "allowed_warning" => RateTone::Warning,
                    _ => RateTone::Plain,
                },
                resets_at,
                info: Box::new(info.clone()),
            }
        }
        K::SystemReminder if e.reminder_body.as_deref().is_some_and(|s| !s.is_empty()) => {
            let body = e.reminder_body.as_deref().unwrap_or_default();
            Pill::Reminder {
                title: text::system_reminder_title(body),
                body: b.text(format!("rb:{}", e.uuid), body),
                expanded,
            }
        }
        K::HookResponse if e.hook_failed == Some(true) => Pill::HookFailure {
            label: e.label.clone(),
            detail,
            stderr: e
                .hook_stderr
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| b.text(format!("hs:{}", e.uuid), s)),
            expanded,
        },
        K::ModelRefusal => Pill::Refusal {
            label: e.label.clone(),
            detail,
            retry: e.refused_user_message_uuid.clone(),
        },
        _ => {
            // A notification is toned by its priority, an info line by its
            // level; a warning-level info line tints the whole row.
            // CC 2.1.316: an engine `color` wins over the priority
            // (`SystemPill.tsx:143-150`).
            let color = (e.kind == K::Notification)
                .then(|| notification_color(e))
                .flatten();
            let icon_tone = match (e.kind, e.priority.as_deref(), e.info_level.as_deref()) {
                _ if color.is_some() => notification_color_tone(color),
                (K::Notification, Some("high"), _) => Tone::Amber,
                (K::Notification, Some("immediate"), _) => Tone::Red,
                (K::Notification, Some("low" | "medium"), _) => Tone::Muted,
                (K::Info, _, Some("notice")) => Tone::Muted,
                (K::Info, _, Some("suggestion")) => Tone::Sky,
                (K::Info, _, Some("warning")) => Tone::Amber,
                _ => base_tone,
            };
            let row_tone = if e.kind == K::Info && e.info_level.as_deref() == Some("warning") {
                Tone::Amber
            } else {
                Tone::Muted
            };
            Pill::Plain {
                icon,
                icon_tone,
                row_tone,
                label: e.label.clone(),
                count: e.count.filter(|c| *c > 1.0),
                detail,
            }
        }
    };
    Some(SystemRow {
        uuid: e.uuid.clone(),
        kind: e.kind,
        pill,
    })
}

/// The entry's `notificationColor` (`warning` / `error`, written by
/// `claudius_client::shared::notification_color`, U01q).
fn notification_color(e: &SystemEntry) -> Option<&str> {
    e.notification_color.as_deref()
}

/// `NOTIFICATION_COLOR_TONE[color]` (`SystemPill.tsx:119-122`); a color
/// the map lacks has no class, so the pill keeps its text color (muted).
pub fn notification_color_tone(color: Option<&str>) -> Tone {
    match color {
        Some("warning") => Tone::Amber,
        Some("error") => Tone::Red,
        _ => Tone::Muted,
    }
}

/// `rateLimitEventPct`: `floor(round(u × 10⁴) / 100)`, clamped to 0–100.
fn rate_limit_pct(u: f64) -> f64 {
    let p = ((u * 1e4).round() / 100.0).floor();
    // `Math.round` is half-up; f64::round is half-away-from-zero, which
    // differs only for negative halves, and the clamp floors those to 0.
    p.clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests;
