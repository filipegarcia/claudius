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

use claudius_client::sdk_filters::is_real_user_display_message;
use claudius_client::state::ChatState;
use claudius_client::task_status::TaskInfo;
use claudius_client::{
    DisplayBlock, DisplayMessage, RateLimitHit, RateLimitInfo, Role, SubagentRetry, SystemEntry,
    SystemEntryKind,
};
use serde_json::Value;

use crate::cards::{self, Card, CardKind, FileLink};
use crate::math;
use crate::prepass;
use crate::rate_limit::{self, Levers};
use crate::source::Changed;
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
    /// its message's new row under the same key; none when no shown
    /// message changed.
    Rows(Vec<usize>),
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
    /// The model-refusal box (the "Edit & retry" lever is the composer's,
    /// U07).
    Refusal {
        label: String,
        detail: Option<String>,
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

/// `UserMessage`.
#[derive(Clone, Debug, PartialEq)]
pub struct UserRow {
    pub uuid: String,
    /// Dimmed "Sending…" until the model has it.
    pub pending: bool,
    pub created_at: Option<f64>,
    /// The latest prompt (sticky at the top of its turn in React).
    pub pinned: bool,
    /// `PeerMessageHeader`: the one-line preview, and whether it's open.
    pub peer: Option<(String, bool)>,
    pub goal_badge: bool,
    pub suggested_badge: bool,
    /// The body; empty while a peer message is collapsed.
    pub body: Vec<UserSegment>,
    /// The footer row (time) shows.
    pub footer: bool,
    /// Pure `!cmd` echo: no badges, no actions.
    pub pure_bash: bool,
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
    pub created_at: Option<f64>,
    pub blocks: Vec<AssistantBlock>,
    /// `RateLimitHitPanel`'s hit (U06e: [`crate::rate_limit::hit_panel`],
    /// at the view's clock).
    pub rate_limit_hit: Option<Box<RateLimitHit>>,
    /// `OpusHighDemandPanel`.
    pub opus_high_demand: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AssistantBlock {
    /// `<Markdown math>`, after [`prepass::preserve_lone_backslashes`]
    /// and [`math::prepare`]; `math` is false past the pathological dollar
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
/// to the last build's (and kept the same blocks), under the same options
/// and session-wide inputs, keeps its row; a rebuilt row keeps the `Arc`
/// of any text that didn't change. So a streaming delta rebuilds one row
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
}

/// The last build's layout over the state's messages.
struct Last {
    /// Its row count.
    rows: usize,
    /// Each state message's position in the chronological order (`memo`'s).
    pos_of: Vec<usize>,
    /// Each chronological position's row in `transcript.rows`.
    row_at: Vec<Option<usize>>,
}

/// A message, its row (none when the level hides it) and what that was
/// built from.
struct Memo {
    message: DisplayMessage,
    /// `isRealUserDisplayMessage` (a regex classification, so kept).
    real: bool,
    kept: Vec<usize>,
    /// What the message's cards read besides it, one per `tool_use` block.
    joins: Vec<Join>,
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
                    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| message_eq(x, y))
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
        let (out, pos_of, row_at) = build(state, opts, self);
        self.cache = std::mem::take(&mut self.next);
        std::mem::swap(&mut self.memo, &mut self.memo_next);
        self.memo_next.clear();
        self.last = Some(Last {
            rows: out.rows.len(),
            pos_of,
            row_at,
        });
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
            Some(rows) => Updated::Rows(rows),
            None => Updated::Built(std::mem::replace(t, self.build(state, opts))),
        }
    }

    /// Rows the last build or update made rather than kept.
    pub fn rebuilt(&self) -> usize {
        self.rebuilt
    }

    /// The changed messages' rows replaced in `t`; `None` (and `t` as it
    /// was) when that could move rows (an order, visibility or option
    /// change, a prompt, ultra-compact's collapse) or `t` isn't the last
    /// build's, so a full build must decide.
    fn patch(
        &mut self,
        t: &mut Transcript,
        state: &ChatState,
        opts: &ViewOptions,
        changed: &Changed,
    ) -> Option<Vec<usize>> {
        let indices: &[usize] = match changed {
            Changed::Everything => return None,
            Changed::Nothing => &[],
            Changed::Messages(ix) => ix,
        };
        let last = self.last.as_ref()?;
        let same_opts = self.inputs.as_ref().is_some_and(|i| i.opts == *opts);
        if !same_opts
            || opts.verbose == Verbose::UltraCompact
            || last.pos_of.len() != state.messages.len()
            || last.rows != t.rows.len()
        {
            return None;
        }
        // Check every change first: a refusal leaves everything untouched.
        let mut work = Vec::with_capacity(indices.len());
        for &i in indices {
            let m = state.messages.get(i)?;
            let pos = *last.pos_of.get(i)?;
            let memo = self.memo.get(pos)?.as_ref()?;
            let old = &memo.message;
            // (A prompt's memo row is a `Row::User`: `in_t` refuses it.)
            let same_place = old.uuid == m.uuid
                && m.role == Role::Assistant
                && old.created_at.map(f64::to_bits) == m.created_at.map(f64::to_bits);
            // The row `t` holds for it is the one the memo made.
            let in_t = match (last.row_at.get(pos)?, &memo.row) {
                (Some(r), Some(Row::Assistant(a))) => {
                    matches!(t.rows.get(*r), Some(Row::Assistant(b)) if Arc::ptr_eq(a, b))
                }
                (None, None) => true,
                _ => false,
            };
            if !same_place || !in_t {
                return None;
            }
            if message_eq(old, m) {
                continue;
            }
            let kept = verbose::kept_if_shown(m, opts.verbose);
            if kept.is_some() != memo.row.is_some() {
                return None;
            }
            work.push((i, pos, kept));
        }
        self.rebuilt = 0;
        let mut replaced = Vec::with_capacity(work.len());
        if work.is_empty() {
            return Some(replaced);
        }
        let disconnected = state.stream_status == "reconnecting";
        let pending_ask = state
            .pending_asks
            .first()
            .and_then(|p| p.0.get("toolUseId"))
            .and_then(Value::as_str);
        let tasks = cards::task_index(state);
        let ctx = cards::Ctx {
            opts,
            state,
            tasks: &tasks,
            disconnected,
            expand_all: verbose::expand_all(opts.verbose),
            pending_ask,
        };
        let row_at = std::mem::take(&mut self.last.as_mut()?.row_at);
        for (i, pos, kept) in work {
            let m = &state.messages[i];
            let row = kept
                .as_ref()
                .map(|kept| Row::Assistant(Arc::new(assistant_row(m, kept, &ctx, self))));
            if let (Some(r), Some(row)) = (row_at[pos], &row) {
                t.rows[r] = row.clone();
                replaced.push(r);
                self.rebuilt += 1;
            }
            self.memo[pos] = Some(Box::new(Memo {
                message: (**m).clone(),
                real: is_real_user_display_message(m),
                kept: kept.unwrap_or_default(),
                joins: joins_of(m, &tasks, state),
                row,
            }));
        }
        if let Some(last) = self.last.as_mut() {
            last.row_at = row_at;
        }
        // The texts the patch kept or made join the cache (the next full
        // build drops the ones nothing reads).
        let next = std::mem::take(&mut self.next);
        self.cache.extend(next);
        Some(replaced)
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
fn chronological(messages: &[Arc<DisplayMessage>]) -> Vec<usize> {
    let mut last = f64::NEG_INFINITY;
    let at: Vec<f64> = messages
        .iter()
        .map(|m| match m.created_at {
            Some(t) if t.is_finite() => {
                last = t;
                t
            }
            _ if last == f64::NEG_INFINITY => 0.0,
            _ => last,
        })
        .collect();
    let mut order: Vec<usize> = (0..messages.len()).collect();
    order.sort_by(|&a, &b| {
        at[a]
            .partial_cmp(&at[b])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.cmp(&b))
    });
    order
}

/// `lastUserUuid`: the real prompt with the latest `createdAt` (ties go to
/// the later one), else the last real prompt.
fn last_user_uuid(messages: &[&DisplayMessage], real: &[bool]) -> String {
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
    if best.is_empty() { fallback } else { best }.to_owned()
}

/// The transcript, each message's chronological position and each
/// position's row.
fn build(
    state: &ChatState,
    opts: &ViewOptions,
    b: &mut RowBuilder,
) -> (Transcript, Vec<usize>, Vec<Option<usize>>) {
    let order = chronological(&state.messages);
    let mut pos_of = vec![0; order.len()];
    for (pos, &i) in order.iter().enumerate() {
        pos_of[i] = pos;
    }
    let mut row_at = vec![None; order.len()];
    let messages: Vec<&DisplayMessage> = order.iter().map(|&i| &*state.messages[i]).collect();
    // What's unchanged since the last build.
    let mut memos: Vec<Option<Box<Memo>>> = messages
        .iter()
        .map(|m| {
            b.take_memo(&m.uuid)
                .filter(|memo| message_eq(&memo.message, m))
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
    let last_user = last_user_uuid(&messages, &real);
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
    } else if opts.catching_up {
        Placeholder::CatchingUp { disconnected }
    } else {
        Placeholder::Splash
    };
    if placeholder != Placeholder::List {
        pills(b, "", &mut rows);
        let t = Transcript {
            placeholder,
            rows,
            last_user_uuid: last_user,
            replaying: state.replaying,
        };
        // No message rows: a patch has nothing to place.
        return (t, Vec::new(), Vec::new());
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
    let fresh = b.inputs.as_ref() != Some(&inputs);
    if fresh {
        b.inputs = Some(inputs);
    }
    let expand_all = verbose::expand_all(opts.verbose);
    let tasks = cards::task_index(state);
    let ctx = cards::Ctx {
        opts,
        state,
        tasks: &tasks,
        disconnected,
        expand_all,
        pending_ask,
    };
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
                if !fresh
                    && memo.row.is_some()
                    && memo.kept == kept
                    && joins_match(&memo.joins, m, &tasks, state) =>
            {
                memo
            }
            (_, kept) => {
                b.rebuilt += usize::from(kept.is_some());
                let row = kept.as_ref().map(|kept| {
                    if m.role == Role::User {
                        Row::User(Arc::new(user_row(m, &last_user, state, opts, b)))
                    } else {
                        Row::Assistant(Arc::new(assistant_row(m, kept, &ctx, b)))
                    }
                });
                Box::new(Memo {
                    message: (*m).clone(),
                    real: real[i],
                    kept: kept.unwrap_or_default(),
                    joins: if m.role == Role::Assistant {
                        joins_of(m, &tasks, state)
                    } else {
                        Vec::new()
                    },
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
    (t, pos_of, row_at)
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
    let Some(cut) = text::fold_cut(text, opts.fold_bytes) else {
        return Fold::Whole;
    };
    if toggled(opts, Toggle::Fold(uuid.to_owned(), index)) {
        return Fold::Expanded;
    }
    let shown = if plain {
        text[..cut].to_owned()
    } else {
        text::folded_markdown(text, cut)
    };
    Fold::Folded {
        shown: b.text(format!("fold:{uuid}:{index}"), &shown),
        hidden_bytes: text.len() - cut,
    }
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
    let peer_label = m
        .peer
        .as_ref()
        .map(|p| p.name.clone().unwrap_or_else(|| p.from.clone()));
    let peer = peer_label.filter(|_| !pure_bash).map(|label| {
        let open = toggled(opts, Toggle::Peer(m.uuid.clone()));
        (text::peer_preview(&label, &text), open)
    });
    let show_body = peer.as_ref().is_none_or(|(_, open)| *open);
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
        // `Markdown.tsx:512-523`: the depth check reads the raw text; the
        // pre-passes run before remark (here, before `user_markdown`).
        if prepass::is_markdown_too_deep(seg) {
            let fold = fold(opts, &m.uuid, n, seg, (false, true), b);
            return UserSegment::Markdown {
                text: b.text(format!("u:{}:{n}", m.uuid), seg),
                fold,
                too_deep: true,
            };
        }
        let kept = prepass::preserve_lone_backslashes(&prepass::keep_literal_asterisks(seg));
        let md = text::user_markdown(&kept);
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
    let stamp = m.created_at.is_some_and(f64::is_finite);
    UserRow {
        uuid: m.uuid.clone(),
        pending: m.pending == Some(true),
        created_at: m.created_at.filter(|t| t.is_finite()),
        pinned: m.uuid == last_user,
        peer,
        goal_badge: goal && !pure_bash,
        suggested_badge: state.suggested_uuids.contains(&m.uuid) && !goal && !pure_bash,
        body,
        // The footer holds the time, Copy and the rewind actions; the
        // native one draws the time (the actions are U07's).
        footer: show_body && stamp,
        pure_bash,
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
                // `Markdown.tsx:512-523`: past the depth cap the raw text
                // shows plain; else the lone-backslash pass runs first.
                let too_deep = prepass::is_markdown_too_deep(text);
                let (shown, math) = if too_deep {
                    (text.clone(), false)
                } else {
                    // `Markdown.tsx:515-523`: the math pass runs last.
                    math::prepare(&prepass::preserve_lone_backslashes(text))
                };
                blocks.push(AssistantBlock::Text {
                    index,
                    fold: fold(opts, &m.uuid, index, &shown, (streaming, too_deep), b),
                    text: b.text(format!("t:{}:{index}", m.uuid), &shown),
                    too_deep,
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
                if name == "AskUserQuestion" && ctx.pending_ask == Some(id.as_str()) {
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
        streaming_live: streaming && !ctx.disconnected,
        aborted: m.aborted == Some(true),
        error_label: m
            .error_tag
            .as_ref()
            .filter(|t| !t.is_empty())
            .map(|t| format!("Error · {}", t.replace('_', " "))),
        created_at: m.created_at.filter(|t| t.is_finite()),
        blocks,
        rate_limit_hit: m.rate_limit_hit.clone().map(Box::new),
        opus_high_demand: m.opus_high_demand == Some(true),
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
            let tier = info
                .rate_limit_type
                .as_deref()
                .map_or("limit", rate_limit_tier);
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

/// `RATE_LIMIT_TYPE_LABEL[type] ?? "limit"`.
fn rate_limit_tier(t: &str) -> &'static str {
    match t {
        "five_hour" => "5-hour limit",
        "seven_day" => "Weekly limit",
        "seven_day_opus" => "Weekly Opus limit",
        "seven_day_sonnet" => "Weekly Sonnet limit",
        "seven_day_overage_included" => "Weekly limit (overage incl.)",
        "overage" => "Extra-usage limit",
        _ => "limit",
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
