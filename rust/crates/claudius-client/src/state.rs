//! `ChatState`: everything `useSession` keeps between renders.
//!
//! # Design
//!
//! The hook is a reducer with side effects. Its state is ~80 `useState`
//! cells plus the `useRef`s its callbacks read; its inputs are SSE
//! messages, user actions, fetch replies and timer expiries; its outputs are
//! the state the UI renders and the I/O it starts. The port keeps exactly
//! that shape, with no React and no I/O:
//!
//! - [`ChatState`] holds every cell and the refs as plain fields. A ref that
//!   mirrors a state cell (`sessionIdRef`, `pendingRef`, `replayingRef`,
//!   `sessionsRef`, `hasMoreAboveRef`, `queueRef`, `pendingPlanRef`,
//!   `modelRef`, the effort mirrors) is that field: the hook writes both
//!   together, or syncs the ref in an effect right after the commit, and
//!   every event is its own commit, so they only differ inside one event
//!   that both writes the cell and reads the ref. The slice that ports such
//!   a reader must check it (no U01c handler is one).
//! - Inputs are methods ([`apply()`](crate::apply::apply) for a
//!   [`ServerEvent`](crate::event::ServerEvent), plus
//!   `on_message`, `fetch_settled`, `timer_fired` and the actions in
//!   `apply.rs`). Each mutates the state in place, as the hook's updaters
//!   would in order, and returns the [`Effect`](crate::effect::Effect)s the hook would have
//!   started, in call order. A `.then()` continuation is a pending entry
//!   keyed by the fetch's id, run by `fetch_settled`; a timer callback is a
//!   [`TimerFn`] keyed by the timer's id, run by `timer_fired`.
//! - [`ChatState::snapshot`] is what the hook returns minus its functions,
//!   with the derived values (`readOnly`, the prompt heads and counts, the
//!   chronologically sorted `messages`, `skippedBootSession`), in the
//!   recorder's snapshot JSON. The golden test compares it after every step.
//! - Types follow what the hook stores. A cell it fills with a value it
//!   built is typed (`bool`, epoch ms as `f64`, [`SessionRecap`]). A cell
//!   it fills straight from an event without checking it holds that JSON:
//!   a [`Field`] (`None` = `undefined`) or a `Value`, so an odd payload
//!   derives what the TS derives (`holder_changed` without `holderId` makes
//!   the tab read-only, as in the TS). Cells owned by later slices are
//!   `Value` / list placeholders with their TS initial values until those
//!   slices type them.
//!
//! U01c drives the simple events (see `apply.rs`), plus what their realistic
//! sequences need from other slices, each flagged where it lives:
//! `replay_done` with the pending-prompts merge (U01k / U01f), the 30 s
//! poll and `refreshSessions` (U01k), and the `requestRecap` /
//! `dismissRecap` actions (U01j). U01d adds the `sdk` messages that build
//! the transcript (`sdk.rs`). U01k adds the session's lifecycle (mount,
//! boot, bind, switch, create, the stream and its recovery) and the
//! `useEffect`s that run after a commit (`lifecycle.rs`, `stream.rs`).

use std::sync::Arc;

use indexmap::{IndexMap, IndexSet};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::api_retry::ApiRetryState;
use crate::boot_guard::{SkippedBoot, scope_skipped_boot};
use crate::effect::{FetchId, FetchOutcome, TimerId};
use crate::effort_wait::{EffortWaitState, NO_EFFORT_WAIT};
use crate::event::{Field, JsObject};
use crate::idle_reconcile::ToolHistoryEntry;
use crate::link_cwd::CwdMarker;
use crate::loops::ScheduledLoop;
use crate::messages::sort_messages_by_chronology;
use crate::prompt_cache::PromptCacheTtl;
use crate::prompt_queue::Keyed;
use crate::sdk::DeltaScratch;
use crate::task_status::TaskInfo;
use crate::types::num;
use crate::{
    AgentTodo, BackgroundBash, DisplayMessage, JsRecord, RateLimitInfo, SystemEntry,
    ToolProgressInfo,
};

/// `ChatState["sessionRecap"]["status"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RecapStatus {
    Idle,
    Loading,
    Ready,
    Error,
}

/// The "Where were we?" banner. `text` / `at` / `origin` come straight off
/// `session_recap`, and `errorReason` off `session_recap_error`'s `message`
/// (`?? "failed"`).
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRecap {
    pub status: RecapStatus,
    pub text: Field,
    pub at: Field,
    pub origin: Field,
    pub error_reason: Field,
}

impl SessionRecap {
    /// `{ status: "idle", text: null, at: null, origin: null, errorReason: null }`.
    pub fn idle() -> Self {
        Self {
            status: RecapStatus::Idle,
            text: Some(Value::Null),
            at: Some(Value::Null),
            origin: Some(Value::Null),
            error_reason: Some(Value::Null),
        }
    }

    fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("status".into(), json!(self.status));
        for (k, v) in [
            ("text", &self.text),
            ("at", &self.at),
            ("origin", &self.origin),
            ("errorReason", &self.error_reason),
        ] {
            if let Some(v) = v {
                m.insert(k.into(), v.clone());
            }
        }
        Value::Object(m)
    }
}

/// `GoalState`, built by `goal_changed`. `text` is the event's truthy
/// `goal` as sent; the rest are `?? null` of their fields. `achieved` means
/// the goal has ENDED; `ended_by` says how (CC 2.1.354): `Limit` when only
/// the stop condition the user wrote into the goal ended it (a neutral
/// "limit reached" strip, not a celebration), `Achieved` otherwise, also
/// for an ended goal from a server that sends no `endedBy`; `None` while
/// the goal is active.
#[derive(Debug, Clone, PartialEq)]
pub struct GoalState {
    pub text: Value,
    pub achieved: bool,
    pub summary: Value,
    pub set_at: Value,
    pub achieved_at: Value,
    pub ended_by: Option<claudius_core::sessions_db::GoalEndedBy>,
}

/// A queued interactive prompt (`PermissionRequestEvent`,
/// `AskUserQuestionEvent`, `McpElicitationRequestEvent`) as the server sent
/// it (U01f types them). The queues key on its `requestId`
/// ([`Keyed`]); one that isn't a string reads as `""`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Prompt(pub Value);

impl Prompt {
    /// `p.nonBlocking`, truthy (CC 2.1.347).
    pub fn non_blocking(&self) -> bool {
        crate::text::truthy(self.0.get("nonBlocking"))
    }
}

impl Keyed for Prompt {
    fn request_id(&self) -> &str {
        self.0
            .get("requestId")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
}

/// A timer callback the machine armed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerFn {
    /// The 30 s safety-net poll (`setInterval(..., 30_000)` on mount).
    SessionsPoll,
    /// `scheduleStreamRecovery`'s backoff: rebind the dead stream (U01k).
    StreamRecovery,
    /// The "Reconnecting" badge's debounce (U01k).
    ReconnectBadge,
    /// The boot's `?prompt=` seed (U01k): the 100 ms wait for a bound
    /// session (`wait`), then the 600 / 250 ms ticks until the turn is idle.
    PromptSeed { wait: bool },
    /// The next try at keeping a lost seed as its session's draft.
    SeedDraft,
    /// The URL writer's 500 ms deferral of `?session=` (U01k).
    UrlWriter,
}

/// What a settled fetch continues with.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Then {
    /// `replay_done`'s `/pending-prompts` merge, for the session bound then.
    PendingPrompts {
        session_id: String,
        /// The plan shown when it was asked for.
        plan: Option<String>,
    },
    /// `requestRecap`'s POST.
    Recap,
    /// A prompt answer's POST (U01f, `prompts.rs`); `uncaught`: the hook
    /// has no `.catch` on it.
    Answer {
        /// The prompt it answers, if it is for one.
        answer: Option<crate::prompts::Answer>,
        uncaught: bool,
    },
    /// `setPermissionMode`'s POST (U01q, `prompts.rs`): the pick's number,
    /// the session it went to and the mode asked for; `for_plan`:
    /// `enter_plan_mode`'s caller waits for it; `allow`: the request to
    /// allow once it has settled.
    Mode {
        req: u64,
        id: String,
        mode: String,
        for_plan: bool,
        allow: Option<crate::prompts::Answer>,
    },
    /// One half of a `refreshSessions` (`disk` is `/api/sessions/all`).
    Sessions { op: u64, disk: bool },
    /// A status action's POST (U01i, `status.rs`).
    Status(crate::status::StatusThen),
    /// `loadOlder`'s transcript page (U01h, `system_events.rs`), and the
    /// `jumpToUuid` it pages for, if any.
    Older(Option<crate::system_events::Jump>),
    /// A todo action's POST (U01g, `task_events.rs`).
    Todos(crate::task_events::TodosThen),
    /// A transcript page `task_snapshot`'s orphan hunt asked for (U01g).
    TaskPage(crate::task_events::TaskHunt),
    /// `moveToActiveAccount`'s POST (U01n, `account.rs`).
    Account,
    /// A queue or send action's fetch (U01j, `queue.rs`).
    Queue(crate::queue::QueueThen),
    /// A boot, bind, switch or create fetch (U01k, `lifecycle.rs`).
    Life(crate::lifecycle::LifeThen),
}

/// The boot's `?prompt=` text, for the session its own create made.
#[derive(Debug, Clone, PartialEq)]
pub struct PromptSeed {
    pub text: String,
    /// The only session it is ever sent to.
    pub session: String,
    /// When the wait for a bound session began.
    pub since: f64,
}

/// What runs after a `refreshSessions` settles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AfterRefresh {
    /// The poll: settle a turn the server says is over.
    Poll,
    /// `result`'s `void refreshSessions()`.
    Nothing,
    /// `createSession`'s `await refreshSessions(); return id` (U01k).
    Created(crate::lifecycle::Created),
    /// The `refreshSessions()` action: its promise's value (U01k).
    Resolve,
}

/// A `refreshSessions` waiting for its two fetches (`Promise.allSettled`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Refresh {
    pub live: Option<FetchOutcome>,
    pub disk: Option<FetchOutcome>,
    pub then: AfterRefresh,
}

/// The hook's state cells (in declaration order) and the refs its callbacks
/// read. See the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatState {
    /// `myTabId`: this mount's tab id (`?tabId=` on the stream URL).
    pub my_tab_id: String,
    /// `defaultCwdRef` (U01k).
    pub default_cwd: Option<String>,
    /// The workspace / customization this chat belongs to (`opts.context` /
    /// `contextRef`, `4d2c5d62`). Scopes `/api/sessions/open-tabs` and sends
    /// `workspaceId` on workspace creates when `cwd` is absent.
    pub context: Option<crate::lifecycle::ChatContextRef>,
    /// Split-view pane mount option (`opts.pane`, `a109c7bc`). Read once at
    /// `mount()` and frozen for the life of the mount.
    pub pane: Option<crate::lifecycle::PaneBoot>,
    /// Whether an empty-URL boot resumes `/api/sessions/open-tabs`'s
    /// `activeId` (`opts.restoreLastActive`, default `true`, `a109c7bc`).
    /// Read once at `mount()` and frozen for the life of the mount.
    pub restore_last_active: bool,
    pub session_id: Option<String>,
    pub ready: bool,
    pub transcript_path: Option<String>,
    pub pending: bool,
    /// `turn_status`'s `backgroundTasks ?? 0`, as sent.
    pub background_tasks: Value,
    pub turn_started_at: Option<f64>,
    pub last_turn_completed_at: Option<f64>,
    /// CC 2.1.347: the bucket the last main-thread cache write landed in
    /// (`observedPromptCacheTtl`); a pure cache hit keeps it.
    pub observed_prompt_cache_ttl: Option<PromptCacheTtl>,
    /// CC 2.1.347: when the last real main-thread call read from or wrote
    /// to the prompt cache (`promptCacheTouchedAt`); cleared by a
    /// compaction or a conversation reset.
    pub prompt_cache_touched_at: Option<f64>,
    /// `holder_changed`'s `holderId`, as sent (`None` = `undefined`).
    pub holder_tab_id: Field,
    /// U23b: the restored tab the chat rests on (`restingId` /
    /// `restingIdRef`): its transcript read off disk, no stream and no CLI,
    /// until the user acts in it. While it's set, `session_id` names that
    /// tab (`sessionId`) but [`ChatState::session_ref`] is `None`
    /// (`sessionIdRef` stays null), so nothing posts to it.
    pub resting_id: Option<String>,
    /// U23a: the Claudius process that owns the resting tab's session
    /// (`ownedElsewhere`, `{ pid, host, takenAt }`), from a create's 409 or
    /// `claim_lost` (as sent: `None` = `undefined`); `null` when none does.
    pub owned_elsewhere: Field,
    /// CC 2.1.354: the conversation a resume POST (a switch's wake POST or
    /// a create with `resume`) found still open in another process, with
    /// the session it was found for (`openElsewhere`); see
    /// [`ChatState::open_elsewhere_notice`].
    pub open_elsewhere: Option<(String, claudius_core::peer_source::OpenElsewhereInfo)>,
    /// The notice the user closed.
    pub(crate) dismissed_elsewhere: Option<(String, claudius_core::peer_source::OpenElsewhereInfo)>,
    /// The transcript, each message shared (U04d): a snapshot
    /// (`ChatState::clone`) copies the list of pointers, and an event that
    /// writes a message copies only that one ([`MessageSlot::message_mut`]).
    /// So a message whose `Arc` two snapshots share is unchanged between
    /// them.
    ///
    /// [`MessageSlot::message_mut`]: crate::MessageSlot::message_mut
    pub messages: Vec<Arc<DisplayMessage>>,
    /// The reducer's lookups into `messages` (U04o): derived, checked
    /// against the list on every lookup, empty in a clone and ignored by
    /// `==` (see `message_index.rs`).
    pub(crate) message_index: crate::message_index::MessageIndex,
    pub system_entries: Vec<SystemEntry>,
    /// U01h.
    pub running_hook: Value,
    /// `runningHookIdRef`: `hook_started`'s `hook_id ?? null`, as sent.
    pub running_hook_id: Value,
    pub needs_input: bool,
    pub tool_progress: JsRecord<ToolProgressInfo>,
    /// U01j.
    pub queue: Vec<Value>,
    /// The prompt FIFOs (U01f); the UI shows each head.
    pub pending_permissions: Vec<Prompt>,
    pub pending_asks: Vec<Prompt>,
    pub pending_elicitations: Vec<Prompt>,
    /// `promptGoneRef`: request ids seen leaving (U01f).
    pub prompt_gone: IndexSet<String>,
    pub feedback_survey: Option<JsObject>,
    pub opus_overload_nudge: Option<JsObject>,
    /// U01h.
    pub api_retry: Option<ApiRetryState>,
    pub long_context_credits_nudge: Option<JsObject>,
    pub auth_failed_nudge: Option<JsObject>,
    pub token_expiring_nudge: Option<JsObject>,
    pub tips: Field,
    /// CC 2.1.332: the `tips` frame's `spinnerVerbs ?? null`, as sent.
    pub spinner_verbs: Value,
    pub session_recap: SessionRecap,
    /// Each `error` event's `message` as sent (`undefined` as `null`).
    pub errors: Vec<Value>,
    pub process_exited: bool,
    /// U01k.
    pub create_error: Option<String>,
    /// `InitInfo`'s lists (U01h).
    pub slash_commands: Vec<String>,
    pub agents: Vec<String>,
    pub main_agent: Field,
    pub account: Field,
    /// `subscriptionTypeRef` (U01i).
    pub subscription_type: Value,
    pub skills: Vec<String>,
    /// U01k / U01h.
    pub cwd: Value,
    pub agent_cwd: Field,
    /// CC 2.1.337: Claude's own folder moves (`cwd_changed` with
    /// `source: "cd"`), in transcript order.
    pub cwd_markers: Vec<CwdMarker>,
    /// The assistant handler's mid-turn estimate, until U01i's
    /// `usage_snapshot` replaces it.
    pub usage: Value,
    pub plan_usage: Value,
    /// U01g.
    pub tasks: JsRecord<TaskInfo>,
    pub live_background_task_ids: Option<IndexSet<String>>,
    /// Each Task's subagent trail, shared per message like `messages`.
    pub subagent_messages: JsRecord<Vec<Arc<DisplayMessage>>>,
    /// U01f (also `pendingPlanRef`).
    pub pending_plan: Value,
    /// U01i.
    pub fast_mode_state: Value,
    pub fast_mode_disabled_reason: Value,
    pub fast_mode_notice: Value,
    pub model_switch_notice: Value,
    pub chat_command_model_notice: Value,
    pub advisor_disabled_notice: Value,
    pub auto_mode_off_notice: Value,
    /// A refused permission-mode switch (`setPermissionMode`'s 409; its
    /// writer is not ported yet, U01q).
    pub mode_change_refused_notice: Value,
    /// `prevFastModeStateRef` (U01i).
    pub prev_fast_mode_state: Value,
    pub prompt_suggestions: Vec<String>,
    pub suggested_uuids: IndexSet<String>,
    pub goal_uuids: IndexSet<String>,
    /// Also `replayingRef`.
    pub replaying: bool,
    /// U01k.
    pub skipped_boot: Option<SkippedBoot>,
    /// `"live"` / `"reconnecting"` (U01k).
    pub stream_status: &'static str,
    /// `replay_done`'s `hasMoreAbove`, as sent (also `hasMoreAboveRef`).
    pub has_more_above: Field,
    /// "Catching up…": an existing session was switched to or resumed and
    /// hasn't replayed yet (U01k).
    pub catching_up: bool,
    pub loading_older: bool,
    /// U01g.
    pub latest_todos: Vec<AgentTodo>,
    pub todos_stale: Value,
    pub todos_auto_cleared: Value,
    /// U01e.
    pub recent_edits: Vec<crate::user_events::RecentEdit>,
    pub background_bashes: JsRecord<BackgroundBash>,
    /// U01g.
    pub scheduled_loops: JsRecord<ScheduledLoop>,
    /// U01j.
    pub sdk_queued_turns: Value,
    /// U01e. `turn_status: idle` marks every entry done.
    pub tool_history: Vec<ToolHistoryEntry>,
    pub session_title: Value,
    pub goal: Option<GoalState>,
    /// The picker mirrors (U01i).
    pub permission_mode: Field,
    pub model: Value,
    pub effort: Value,
    pub applied_effort: Field,
    /// `effortWaitRef`, and `effortChangeWaits` is its `waits`.
    pub effort_wait: EffortWaitState,
    pub effort_change_waits: bool,
    pub ultracode: bool,
    /// The `fastMode` cell: the last toggle the user made. The hook returns
    /// [`ChatState::effective_fast_mode`] instead (CC 2.1.341).
    pub fast_mode: bool,
    /// `fastAwaitingEngine` (CC 2.1.341): a toggle the engine hasn't
    /// reported a `fast_mode_state` after yet.
    pub fast_awaiting_engine: bool,
    pub advisor_model: Option<String>,
    /// Whether the bound session's server still has the advisor; `None`
    /// until it says ([`ChatState::advisor_offered`]).
    pub advisor_available: Option<bool>,
    /// The polled list (U01k), as merged from the two endpoints.
    pub sessions: Vec<Value>,
    pub accounts_configured: f64,
    // ---- refs the SSE / replay lifecycle reads (U01k) ----
    pub reconnect_timer: Option<TimerId>,
    pub reconnect_attempts: u32,
    pub stream_down_since: Option<f64>,
    pub badge_timer: Option<TimerId>,
    pub switch_gen: u64,
    /// `document.hidden`, which the host keeps current (or reports with
    /// `visibility_changed`, which also runs the hook's listener).
    pub hidden: bool,
    /// The machine's mirror of `window.location.href` (U01k): set by
    /// `mount`, by the machine's own `replaceState`s and by the host's
    /// `set_location` for a navigation it made.
    pub location: String,
    /// `performance.timeOrigin`: this page load's id for the boot guard.
    pub page_load: f64,
    /// How [`ChatState::mount_woken`] boots; `None` for a page's own boot.
    pub(crate) boot_as: Option<crate::lifecycle::Woken>,
    /// `usePathname()`: the committed route (`None` off the Next router).
    /// Set it before `mount`; later changes go through `set_pathname`.
    pub pathname: Option<String>,
    /// The URL writer's pending `?session=` write (U01k).
    pub(crate) url_write: Option<crate::lifecycle::UrlWrite>,
    /// Monotonic programmatic navigation-intent counter (`navIntentSeq()`,
    /// `7840b6aa` / `265e4aca`).
    pub nav_intent_seq: u64,
    /// Frozen at `mount()` from `self.pane` (`paneBoot` lazy `useState`).
    pub(crate) pane_boot: Option<crate::lifecycle::PaneBoot>,
    /// Frozen at `mount()` from `self.restore_last_active`.
    pub(crate) restore_last_active_boot: bool,
    /// The session the armed stream recovery rebinds (its closure's `id`).
    pub reconnect_session: String,
    /// `eventSourceRef.current`.
    pub event_source: Option<crate::effect::StreamId>,
    /// Every `EventSource` the machine opened, with what its callbacks
    /// close over.
    pub streams: IndexMap<crate::effect::StreamId, crate::stream::Stream>,
    /// The boot's `?prompt=` seed until it is sent (U01k).
    pub prompt_seed: Option<PromptSeed>,
    // ---- refs the message reducer reads (U01d, U01e, U01h) ----
    /// `scratchRef`: per-message stream delta scratch.
    pub scratch: IndexMap<String, DeltaScratch>,
    /// `lastAssistantUuidRef`: what new system entries anchor after.
    pub last_assistant_uuid: String,
    /// `countedUsageRef`: the message ids whose usage the estimate holds.
    /// It grows with the transcript, so it is shared like `messages` (U04d):
    /// a snapshot copies the pointer, an insert after it copies the set.
    pub counted_usage: Arc<IndexSet<String>>,
    pub last_rate_limit_info: Option<RateLimitInfo>,
    /// `fallbackModelRef`: `ready`'s `fallbackModel ?? null`, as sent.
    pub fallback_model: Value,
    /// `seenResultUuidsRef`; shared as `counted_usage` is.
    pub seen_result_uuids: Arc<IndexSet<String>>,
    pub handled_fast_credits_notice_uuids: IndexSet<String>,
    /// `handledUnknownModelWarningIdsRef` (CC 2.1.316): the server-minted
    /// unknown-model warning ids already shown, as [`crate::status::warning_key`]
    /// keys. Never cleared.
    pub handled_unknown_model_warning_ids: IndexSet<String>,
    /// `permissionModeReqRef` (CC 2.1.314): counts `setPermissionMode`
    /// calls, so only the newest one's 409 shows. Never reset.
    pub permission_mode_req: u64,
    /// The latest pick without an answer, and the mode known before it.
    pub(crate) permission_mode_before: Option<(u64, Field)>,
    pub pending_compact: bool,
    pub seen_compact_slash_uuids: IndexSet<String>,
    pub applied_wakeup_stops: IndexSet<String>,
    pub scope_message_id: IndexMap<String, String>,
    /// `promptCacheStreamStartRef` (CC 2.1.347): the main-thread
    /// `message_start` time per Anthropic message id, read by its
    /// assistant message for `promptCacheTouchedAt`.
    pub prompt_cache_stream_start: IndexMap<String, f64>,
    // ---- the machine's own bookkeeping ----
    pub(crate) next_fetch: u64,
    pub(crate) next_timer: u64,
    pub(crate) next_stream: u64,
    /// What the last commit's effects saw (U01k, `lifecycle.rs`).
    pub(crate) committed: Option<crate::lifecycle::Committed>,
    /// The boot effect's cleanup ran (`cancelled`).
    pub(crate) unmounted: bool,
    pub(crate) next_refresh: u64,
    /// The messages whose send got no good answer (its reply may be all that
    /// was lost), with session and uuid, for when they are sent again
    /// (GF827). By `send_key`.
    pub(crate) unanswered: IndexMap<u64, (String, String)>,
    pub(crate) in_flight: IndexMap<FetchId, Then>,
    pub(crate) refreshes: IndexMap<u64, Refresh>,
    /// Armed timers: the callback, and whether it repeats (an interval).
    pub(crate) timers: IndexMap<TimerId, (TimerFn, bool)>,
}

impl ChatState {
    /// The state of a fresh mount (every cell at its TS initial value),
    /// for the tab `my_tab_id`.
    pub fn new(my_tab_id: impl Into<String>) -> Self {
        Self {
            my_tab_id: my_tab_id.into(),
            default_cwd: None,
            context: None,
            pane: None,
            restore_last_active: true,
            session_id: None,
            ready: false,
            transcript_path: None,
            pending: false,
            background_tasks: json!(0),
            turn_started_at: None,
            last_turn_completed_at: None,
            observed_prompt_cache_ttl: None,
            prompt_cache_touched_at: None,
            holder_tab_id: Some(Value::Null),
            resting_id: None,
            owned_elsewhere: Some(Value::Null),
            open_elsewhere: None,
            dismissed_elsewhere: None,
            messages: Vec::new(),
            message_index: Default::default(),
            system_entries: Vec::new(),
            running_hook: Value::Null,
            running_hook_id: Value::Null,
            needs_input: false,
            tool_progress: JsRecord::new(),
            queue: Vec::new(),
            pending_permissions: Vec::new(),
            pending_asks: Vec::new(),
            pending_elicitations: Vec::new(),
            prompt_gone: IndexSet::new(),
            feedback_survey: None,
            opus_overload_nudge: None,
            api_retry: None,
            long_context_credits_nudge: None,
            auth_failed_nudge: None,
            token_expiring_nudge: None,
            tips: Some(json!([])),
            spinner_verbs: Value::Null,
            session_recap: SessionRecap::idle(),
            errors: Vec::new(),
            process_exited: false,
            create_error: None,
            slash_commands: Vec::new(),
            agents: Vec::new(),
            main_agent: Some(Value::Null),
            account: Some(Value::Null),
            subscription_type: Value::Null,
            skills: Vec::new(),
            cwd: Value::Null,
            agent_cwd: Some(Value::Null),
            cwd_markers: Vec::new(),
            usage: Value::Null,
            plan_usage: Value::Null,
            tasks: JsRecord::new(),
            live_background_task_ids: None,
            subagent_messages: JsRecord::new(),
            pending_plan: Value::Null,
            fast_mode_state: Value::Null,
            fast_mode_disabled_reason: Value::Null,
            fast_mode_notice: Value::Null,
            model_switch_notice: Value::Null,
            chat_command_model_notice: Value::Null,
            advisor_disabled_notice: Value::Null,
            auto_mode_off_notice: Value::Null,
            mode_change_refused_notice: Value::Null,
            prev_fast_mode_state: Value::Null,
            prompt_suggestions: Vec::new(),
            suggested_uuids: IndexSet::new(),
            goal_uuids: IndexSet::new(),
            replaying: true,
            skipped_boot: None,
            stream_status: "live",
            has_more_above: Some(Value::Bool(false)),
            catching_up: false,
            loading_older: false,
            latest_todos: Vec::new(),
            todos_stale: Value::Bool(false),
            todos_auto_cleared: Value::Null,
            recent_edits: Vec::new(),
            background_bashes: JsRecord::new(),
            scheduled_loops: JsRecord::new(),
            sdk_queued_turns: json!(0),
            tool_history: Vec::new(),
            session_title: Value::Null,
            goal: None,
            permission_mode: Some(json!("default")),
            model: Value::Null,
            effort: json!("auto"),
            applied_effort: None,
            effort_wait: NO_EFFORT_WAIT,
            effort_change_waits: false,
            ultracode: false,
            fast_mode: false,
            fast_awaiting_engine: false,
            advisor_model: None,
            advisor_available: None,
            sessions: Vec::new(),
            accounts_configured: 0.0,
            reconnect_timer: None,
            reconnect_attempts: 0,
            stream_down_since: None,
            badge_timer: None,
            switch_gen: 0,
            hidden: false,
            location: String::new(),
            page_load: 0.0,
            boot_as: None,
            pathname: None,
            url_write: None,
            nav_intent_seq: 0,
            pane_boot: None,
            restore_last_active_boot: true,
            reconnect_session: String::new(),
            event_source: None,
            streams: IndexMap::new(),
            prompt_seed: None,
            scratch: IndexMap::new(),
            last_assistant_uuid: String::new(),
            counted_usage: Arc::default(),
            last_rate_limit_info: None,
            fallback_model: Value::Null,
            seen_result_uuids: Arc::default(),
            handled_fast_credits_notice_uuids: IndexSet::new(),
            handled_unknown_model_warning_ids: IndexSet::new(),
            permission_mode_req: 0,
            permission_mode_before: None,
            pending_compact: false,
            seen_compact_slash_uuids: IndexSet::new(),
            applied_wakeup_stops: IndexSet::new(),
            scope_message_id: IndexMap::new(),
            prompt_cache_stream_start: IndexMap::new(),
            next_fetch: 0,
            next_timer: 0,
            next_stream: 0,
            committed: None,
            unmounted: false,
            next_refresh: 0,
            unanswered: IndexMap::new(),
            in_flight: IndexMap::new(),
            refreshes: IndexMap::new(),
            timers: IndexMap::new(),
        }
    }

    /// `readOnly`: another tab holds the write lock (`holderTabId !== null
    /// && holderTabId !== myTabId`; `undefined` counts as another tab), or
    /// another Claudius process owns the session (U23a: `ownedElsewhere !==
    /// null`).
    pub fn read_only(&self) -> bool {
        let other_tab = match &self.holder_tab_id {
            Some(Value::Null) => false,
            Some(Value::String(s)) => *s != self.my_tab_id,
            _ => true,
        };
        other_tab || self.is_owned_elsewhere()
    }

    /// U23a: another Claudius process owns the session (`ownedElsewhere !==
    /// null`): "Take over" resumes it with `takeover: true`, and the page
    /// never claims it on its own.
    pub fn is_owned_elsewhere(&self) -> bool {
        self.owned_elsewhere != Some(Value::Null)
    }

    /// `resting` (U23b): the chat shows a restored tab's transcript without
    /// a live session (`restingId !== null && restingId === sessionId`).
    pub fn resting(&self) -> bool {
        self.resting_id.is_some() && self.resting_id == self.session_id
    }

    /// `sessionIdRef.current`: the session, unless the chat only rests on
    /// it (U23b: resting keeps the ref null while `sessionId` names the
    /// tab).
    pub(crate) fn session_ref(&self) -> Option<String> {
        if self.resting_id.is_some() {
            return None;
        }
        self.session_id.clone()
    }

    /// `openElsewhereNotice` (CC 2.1.354): the other process holding the
    /// shown session open, while the session it was found for is shown. The
    /// chat's notice reads `peer_source::open_elsewhere_notice` /
    /// `open_elsewhere_title` of it.
    pub fn open_elsewhere_notice(&self) -> Option<&claudius_core::peer_source::OpenElsewhereInfo> {
        self.open_elsewhere
            .as_ref()
            .filter(|(id, _)| self.session_id.as_deref() == Some(id.as_str()))
            .map(|(_, info)| info)
    }

    /// `skippedBootSession`: the skipped session's id while the fresh one it
    /// was skipped for is bound (`scopeSkippedBoot(skippedBoot, sessionId)?.id
    /// ?? null`).
    pub fn skipped_boot_session(&self) -> Option<String> {
        scope_skipped_boot(self.skipped_boot.clone(), self.session_id.as_deref()).map(|b| b.id)
    }

    /// The permission requests Claude is waiting on (not `nonBlocking`), in
    /// arrival order: `pendingPermissions.filter((p) => !p.nonBlocking)`
    /// (CC 2.1.347). The modal shows the first.
    pub fn pending_blocking_permissions(&self) -> impl Iterator<Item = &Prompt> {
        self.pending_permissions
            .iter()
            .filter(|p| !p.non_blocking())
    }

    /// `pendingBlockingPermission`: the modal's request.
    pub fn pending_blocking_permission(&self) -> Option<&Prompt> {
        self.pending_blocking_permissions().next()
    }

    /// `pendingBlockingPermissionCount`: the modal's "1 of N".
    pub fn pending_blocking_permission_count(&self) -> usize {
        self.pending_blocking_permissions().count()
    }

    /// `pendingNonBlockingPermission`: the oldest `nonBlocking` request (an
    /// action auto mode blocked, offered after the turn went on without
    /// it), docked above the composer instead of the modal (CC 2.1.347).
    pub fn pending_non_blocking_permission(&self) -> Option<&Prompt> {
        self.pending_permissions.iter().find(|p| p.non_blocking())
    }

    /// `fastMode` as the hook returns it: what the badge and the toggle
    /// show (`effectiveFastMode(fastMode, fastModeState, fastAwaitingEngine)`,
    /// CC 2.1.341).
    pub fn effective_fast_mode(&self) -> bool {
        crate::shared::effective_fast_mode(
            self.fast_mode,
            &self.fast_mode_state,
            self.fast_awaiting_engine,
        )
    }

    /// The timer callbacks armed now.
    pub fn armed_timers(&self) -> impl Iterator<Item = (TimerId, TimerFn)> + '_ {
        self.timers.iter().map(|(id, (f, _))| (*id, *f))
    }

    /// What `useSession()` returns minus its actions, in snapshot JSON (the
    /// hook's key order; a top-level `undefined` is `{"$undefined": true}`,
    /// `Record`s are `[key, value]` pairs, `Set`s arrays).
    pub fn snapshot(&self) -> Value {
        fn ser<T: Serialize + ?Sized>(v: &T) -> Value {
            serde_json::to_value(v).expect("snapshot types serialize")
        }
        fn field(f: &Field) -> Value {
            f.clone().unwrap_or_else(|| json!({ "$undefined": true }))
        }
        fn time(t: Option<f64>) -> Value {
            t.map_or(Value::Null, num::to_value)
        }
        fn record<T: Serialize>(r: &JsRecord<T>) -> Value {
            Value::Array(r.iter().map(|(k, v)| json!([k, ser(v)])).collect())
        }
        fn opt<T: Serialize>(v: &Option<T>) -> Value {
            v.as_ref().map_or(Value::Null, ser)
        }
        fn set(s: &IndexSet<String>) -> Value {
            Value::Array(s.iter().map(|x| Value::String(x.clone())).collect())
        }
        fn head(list: &[Prompt]) -> Value {
            list.first().map_or(Value::Null, |p| p.0.clone())
        }
        let mut messages = self.messages.clone();
        sort_messages_by_chronology(&mut messages);
        let goal = self.goal.as_ref().map_or(Value::Null, |g| {
            json!({
                "text": g.text,
                "achieved": g.achieved,
                "summary": g.summary,
                "setAt": g.set_at,
                "achievedAt": g.achieved_at,
                "endedBy": g.ended_by,
            })
        });
        let blocking: Vec<&Prompt> = self.pending_blocking_permissions().collect();
        let entries: [(&str, Value); 91] = [
            ("sessionId", opt(&self.session_id)),
            ("ready", json!(self.ready)),
            ("pending", json!(self.pending)),
            ("backgroundTasks", self.background_tasks.clone()),
            ("turnStartedAt", time(self.turn_started_at)),
            ("lastTurnCompletedAt", time(self.last_turn_completed_at)),
            (
                "observedPromptCacheTtl",
                opt(&self.observed_prompt_cache_ttl),
            ),
            ("promptCacheTouchedAt", time(self.prompt_cache_touched_at)),
            ("readOnly", json!(self.read_only())),
            ("resting", json!(self.resting())),
            ("ownedElsewhere", field(&self.owned_elsewhere)),
            ("messages", ser(&messages)),
            ("systemEntries", ser(&self.system_entries)),
            ("runningHook", self.running_hook.clone()),
            ("needsInput", json!(self.needs_input)),
            ("toolProgress", record(&self.tool_progress)),
            ("queue", ser(&self.queue)),
            ("pendingPermission", head(&self.pending_permissions)),
            (
                "pendingPermissionCount",
                json!(self.pending_permissions.len()),
            ),
            (
                "pendingBlockingPermission",
                blocking.first().map_or(Value::Null, |p| p.0.clone()),
            ),
            ("pendingBlockingPermissionCount", json!(blocking.len())),
            (
                "pendingNonBlockingPermission",
                self.pending_non_blocking_permission()
                    .map_or(Value::Null, |p| p.0.clone()),
            ),
            ("pendingAsk", head(&self.pending_asks)),
            ("pendingAskCount", json!(self.pending_asks.len())),
            ("pendingElicitation", head(&self.pending_elicitations)),
            (
                "pendingElicitationCount",
                json!(self.pending_elicitations.len()),
            ),
            ("feedbackSurvey", opt(&self.feedback_survey)),
            ("opusOverloadNudge", opt(&self.opus_overload_nudge)),
            ("apiRetry", opt(&self.api_retry)),
            (
                "longContextCreditsNudge",
                opt(&self.long_context_credits_nudge),
            ),
            ("authFailedNudge", opt(&self.auth_failed_nudge)),
            ("tokenExpiringNudge", opt(&self.token_expiring_nudge)),
            ("tips", field(&self.tips)),
            ("spinnerVerbs", self.spinner_verbs.clone()),
            ("sessionRecap", self.session_recap.to_value()),
            ("errors", ser(&self.errors)),
            ("processExited", json!(self.process_exited)),
            ("createError", opt(&self.create_error)),
            ("slashCommands", ser(&self.slash_commands)),
            ("agents", ser(&self.agents)),
            ("mainAgent", field(&self.main_agent)),
            ("account", field(&self.account)),
            ("transcriptPath", opt(&self.transcript_path)),
            ("skippedBootSession", opt(&self.skipped_boot_session())),
            (
                "openElsewhereNotice",
                self.open_elsewhere_notice().map_or(
                    Value::Null,
                    claudius_core::peer_source::OpenElsewhereInfo::to_value,
                ),
            ),
            (
                "accountsConfigured",
                num::to_value(self.accounts_configured),
            ),
            ("permissionMode", field(&self.permission_mode)),
            ("model", self.model.clone()),
            ("effort", self.effort.clone()),
            ("appliedEffort", field(&self.applied_effort)),
            ("effortChangeWaits", json!(self.effort_change_waits)),
            ("ultracode", json!(self.ultracode)),
            ("fastMode", json!(self.effective_fast_mode())),
            ("advisorModel", opt(&self.advisor_model)),
            ("sessions", ser(&self.sessions)),
            ("skills", ser(&self.skills)),
            ("cwd", self.cwd.clone()),
            ("agentCwd", field(&self.agent_cwd)),
            ("cwdMarkers", ser(&self.cwd_markers)),
            ("usage", self.usage.clone()),
            ("planUsage", self.plan_usage.clone()),
            ("tasks", record(&self.tasks)),
            (
                "liveBackgroundTaskIds",
                self.live_background_task_ids
                    .as_ref()
                    .map_or(Value::Null, set),
            ),
            ("subagentMessages", record(&self.subagent_messages)),
            ("pendingPlan", self.pending_plan.clone()),
            ("fastModeState", self.fast_mode_state.clone()),
            (
                "fastModeDisabledReason",
                self.fast_mode_disabled_reason.clone(),
            ),
            ("fastModeNotice", self.fast_mode_notice.clone()),
            ("modelSwitchNotice", self.model_switch_notice.clone()),
            (
                "chatCommandModelNotice",
                self.chat_command_model_notice.clone(),
            ),
            (
                "advisorDisabledNotice",
                self.advisor_disabled_notice.clone(),
            ),
            ("autoModeOffNotice", self.auto_mode_off_notice.clone()),
            (
                "modeChangeRefusedNotice",
                self.mode_change_refused_notice.clone(),
            ),
            ("promptSuggestions", ser(&self.prompt_suggestions)),
            ("suggestedUuids", set(&self.suggested_uuids)),
            ("goalUuids", set(&self.goal_uuids)),
            ("replaying", json!(self.replaying)),
            ("streamStatus", json!(self.stream_status)),
            ("hasMoreAbove", field(&self.has_more_above)),
            ("catchingUp", json!(self.catching_up)),
            ("loadingOlder", json!(self.loading_older)),
            ("latestTodos", ser(&self.latest_todos)),
            ("todosStale", self.todos_stale.clone()),
            ("recentEdits", ser(&self.recent_edits)),
            ("backgroundBashes", record(&self.background_bashes)),
            ("scheduledLoops", record(&self.scheduled_loops)),
            ("sdkQueuedTurns", self.sdk_queued_turns.clone()),
            ("toolHistory", ser(&self.tool_history)),
            ("sessionTitle", self.session_title.clone()),
            ("goal", goal),
            ("todosAutoCleared", self.todos_auto_cleared.clone()),
        ];
        Value::Object(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_is_strict_inequality_with_this_tab() {
        let mut s = ChatState::new("tab-1");
        assert!(!s.read_only());
        s.holder_tab_id = Some(json!("tab-1"));
        assert!(!s.read_only());
        s.holder_tab_id = Some(json!("tab-2"));
        assert!(s.read_only());
        s.holder_tab_id = None;
        assert!(s.read_only());
        s.holder_tab_id = Some(json!(1));
        assert!(s.read_only());
    }

    #[test]
    fn skipped_boot_is_scoped_to_the_fresh_session() {
        let mut s = ChatState::new("tab-1");
        let old = || Some("old".to_owned());
        assert_eq!(s.skipped_boot_session(), None);
        s.skipped_boot = Some(SkippedBoot {
            id: "old".into(),
            fresh_id: None,
        });
        assert_eq!(s.skipped_boot_session(), old());
        s.session_id = Some("old".into());
        assert_eq!(s.skipped_boot_session(), None);
        s.session_id = Some("other".into());
        assert_eq!(s.skipped_boot_session(), old());
        s.skipped_boot.as_mut().unwrap().fresh_id = Some("fresh".into());
        assert_eq!(s.skipped_boot_session(), None);
        s.session_id = Some("fresh".into());
        assert_eq!(s.skipped_boot_session(), old());
        // `!boundId`: an empty id counts as nothing bound yet.
        s.session_id = Some(String::new());
        assert_eq!(s.skipped_boot_session(), old());
    }

    #[test]
    fn the_snapshot_sorts_messages_by_time() {
        use crate::{DisplayBlock, Role};
        let mut s = ChatState::new("tab-1");
        for (uuid, at) in [("late", 20.0), ("early", 10.0)] {
            let mut m = DisplayMessage::new(uuid, Role::User, vec![DisplayBlock::text("x")]);
            m.created_at = Some(at);
            s.messages.push(m.into());
        }
        let snap = s.snapshot();
        let uuids: Vec<&str> = snap["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["uuid"].as_str().unwrap())
            .collect();
        assert_eq!(uuids, ["early", "late"]);
        assert_eq!(s.messages[0].uuid, "late", "the state keeps arrival order");
    }

    /// GF1034: the server says when the chat is open elsewhere, and no longer.
    #[test]
    fn the_open_elsewhere_notice_comes_and_goes() {
        let mut s = ChatState::new("tab-1");
        s.session_id = Some("s1".into());
        let pid = |s: &ChatState| s.open_elsewhere_notice().map(|i| i.pid);
        let there = json!({"pid": 7, "name": null, "entrypoint": "cli"});
        s.on_open_elsewhere(Some(&there));
        assert_eq!(pid(&s), Some(7));
        s.dismiss_open_elsewhere();
        // Connected again.
        s.on_open_elsewhere(Some(&there));
        assert_eq!(pid(&s), None);
        s.on_open_elsewhere(Some(&json!({"pid": 8})));
        assert_eq!(pid(&s), Some(8));
        s.on_open_elsewhere(Some(&Value::Null));
        assert_eq!(pid(&s), None);
        s.on_open_elsewhere(Some(&there));
        assert_eq!(pid(&s), Some(7));
    }

    #[test]
    fn a_fresh_snapshot_has_every_key_once() {
        let snap = ChatState::new("tab-1").snapshot();
        let keys = snap.as_object().unwrap();
        assert_eq!(keys.len(), 91);
        assert_eq!(keys["appliedEffort"], json!({ "$undefined": true }));
        assert_eq!(keys["readOnly"], json!(false));
        assert_eq!(keys["resting"], json!(false));
        assert_eq!(keys["ownedElsewhere"], Value::Null);
        assert_eq!(keys["openElsewhereNotice"], Value::Null);
    }

    #[test]
    fn resting_keeps_the_ref_null_and_an_owner_makes_it_read_only() {
        let mut s = ChatState::new("tab-1");
        s.session_id = Some("sess-1".into());
        assert_eq!(s.session_ref().as_deref(), Some("sess-1"));
        s.resting_id = Some("sess-1".into());
        assert!(s.resting());
        assert_eq!(s.session_ref(), None);
        assert!(!s.read_only());
        s.owned_elsewhere = Some(json!({ "pid": 1, "host": "h", "takenAt": 2 }));
        assert!(s.read_only() && s.is_owned_elsewhere());
        // `undefined` (a `claim_lost` without an owner) isn't `null` either.
        s.owned_elsewhere = None;
        assert!(s.read_only());
    }
}
