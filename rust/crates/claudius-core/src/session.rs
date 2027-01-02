//! One live agent session — port of the `Session` class in
//! `lib/server/session.ts`.
//!
//! Shape: all mutable state lives in one `std::sync::Mutex<State>` that is
//! never held across an `.await`. `broadcast` runs under that lock and fans
//! out over unbounded channels, so `subscribe()` (replay + register) is
//! atomic with respect to new events — the same guarantee the TS code gets
//! for free from the single-threaded event loop.
//!
//! Ported: replay buffer + window, `subscribe` ordering, `sendInput`
//! (text / images / slash, reminder prefixes), `canUseTool` →
//! permission / AskUserQuestion / ExitPlanMode prompts, elicitations,
//! interrupt, permission mode, model, turn status + subagent task tracking,
//! usage accounting, goal tool, server-side queue, transcript replay on
//! resume. See `rust/PORT_PLAN.md` for what is still TS-only.

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, TryLockError, Weak};

use async_trait::async_trait;
use claudius_agent::{
    CanUseTool, ElicitationRequest, HookMatcher, McpServerConfig, OnElicitation, Options,
    PermissionResult, Query, QueryHandle, SystemPrompt, ThinkingConfig, ToolDef, ToolOutput,
    ToolPermissionContext, ToolServer, folder, hook_fn, js,
};
use futures::FutureExt;
use indexmap::IndexMap;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

use crate::effort;
use crate::events::{
    self, REPLAY_SKIP_TYPES, allow_rule_suggestions, build_session_snapshot, ev_type,
    should_buffer_event,
};
use crate::jsonl_watch::{self, Fired, JsonlWatch};
use crate::model_recognition::{self, JsObject};
use crate::permission_mode_record::{permission_mode_record, read_permission_mode_record};
use crate::prompt_events;
use crate::queue_db::{self, ImageInput, NewQueued, QueuedRow};
use crate::session_recap;
use crate::session_tasks_db::{self, TaskEntry};
use crate::session_titles;
use crate::sessions_db::{self, SdkCumulative, SessionGoal, UsageTotals};
use crate::settings::{self, Scope};
use crate::todos;
use crate::user_prompt::extract_user_prompt_text;
use crate::user_rejected::{UserRejectedIds, stamp_user_rejected_tool_results};
use crate::{log, now_ms, paths, sessions_store};

/// The create route's untyped option reads (S27d).
pub mod create_options;
/// `sendInput`'s reads of the raw input: slash parts, image blocks (S29).
mod elsewhere;
mod input;
/// The live-`system/init` hooks behind [`Session::broadcast`] (S28a).
mod live_init;
/// What a connecting tab is sent, and what was ever sent.
mod replay_buffer;
/// The transcript-folder check at session start (CC 2.1.354).
pub mod transcript_dir;

/// What the user picked for this chat alone.
mod picks;
mod recovery;
mod untaken;

pub(crate) use elsewhere::Wait;
pub use picks::picked_model;
pub use recovery::Replay;

pub use replay_buffer::BUFFER_CAP;
use replay_buffer::{ReplayBuffer, Sent};

/// The state bag's key of the `!` shell's folder. Not in the TS.
const BASH_FOLDER_KEY: &str = "bashFolder";
/// How long the reader waits for the time of a file that Claude just read.
const READ_TIME: std::time::Duration = std::time::Duration::from_secs(1);

/// `recentDenials` keeps the last 20 permission denials (`/permissions` → Recent Denials).
pub const RECENT_DENIALS_CAP: usize = 20;
pub const TODO_TASK_TOOL_NAMES: [&str; 5] = [
    "TodoWrite",
    "TaskCreate",
    "TaskGet",
    "TaskUpdate",
    "TaskList",
];
/// The in-process goal MCP server's name (`GOAL_MCP_SERVER_NAME` in
/// `lib/server/mcp-in-process.ts`).
pub const GOAL_MCP_SERVER_NAME: &str = "claudius_goal";
/// Claudius's in-process goal tool (`GOAL_TOOL_NAME`). `canUseTool`
/// auto-allows it, but with `permissions.denyInsteadOfPrompting` (CC 2.1.319)
/// the engine denies a call that would prompt before `canUseTool` is asked, so
/// it's pre-approved in `allowedTools` too.
pub const GOAL_TOOL_NAME: &str = "mcp__claudius_goal__report_goal_achieved";
/// `SESSION_ALLOWED_TOOLS`, the session's `Options.allowedTools`: the
/// todo/task tools plus the goal tool.
pub const SESSION_ALLOWED_TOOLS: [&str; 6] = [
    TODO_TASK_TOOL_NAMES[0],
    TODO_TASK_TOOL_NAMES[1],
    TODO_TASK_TOOL_NAMES[2],
    TODO_TASK_TOOL_NAMES[3],
    TODO_TASK_TOOL_NAMES[4],
    GOAL_TOOL_NAME,
];
pub const RESTRICTED_MODE_DISALLOWED_TOOLS: [&str; 6] = [
    "Bash",
    "BashOutput",
    "Monitor",
    "TaskStop",
    "WebFetch",
    "PowerShell",
];

/// The `crossSessionInbound` passed on with the session, which wins over the
/// settings files: the user's, unless the folder's own (`local`, else
/// `project`) is stricter. `None`: the user has none, and the CLI reads the
/// folder's itself.
pub(crate) fn inbound_policy<'a>(
    user: Option<&'a Value>,
    project: Option<&'a Value>,
    local: Option<&'a Value>,
) -> Option<&'a str> {
    let strictness = |v: &str| ["accept", "hold", "refuse"].iter().position(|p| *p == v);
    let valid = |v: Option<&'a Value>| v?.as_str().filter(|v| strictness(v).is_some());
    let user = valid(user)?;
    let folder = valid(local).or_else(|| valid(project));
    Some(
        folder
            .filter(|f| strictness(f) > strictness(user))
            .unwrap_or(user),
    )
}

/// `new Session(opts)` — deserializes straight from a `CreateSessionRequest`
/// body (camelCase), plus Rust-only runtime knobs.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionOptions {
    pub id: Option<String>,
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub agent: Option<String>,
    pub max_budget_usd: Option<f64>,
    pub task_budget_tokens: Option<f64>,
    pub max_turns: Option<f64>,
    pub fallback_model: Option<String>,
    pub sandbox_enabled: Option<bool>,
    pub sandbox_filesystem_disabled: Option<bool>,
    /// Forwarded to the CLI's settings as it came, so a string stays a
    /// string ([`create_options`]).
    pub sandbox_network_allowed_domains: Option<Value>,
    pub sandbox_network_strict_allowlist: Option<bool>,
    pub sandbox_allow_saved_logins: Option<bool>,
    pub sandbox_allow_new_repositories: Option<bool>,
    /// Every shell command stays in the sandbox, also where the mode or a
    /// rule would let one out.
    pub sandbox_disallow_unsandboxed_commands: Option<bool>,
    #[serde(rename = "enable1mContext")]
    pub enable_1m_context: Option<bool>,
    pub persist_session: Option<bool>,
    pub additional_directories: Option<Vec<String>>,
    pub system_prompt_append: Option<String>,
    pub plan_mode_instructions: Option<String>,
    pub permission_mode: Option<String>,
    pub restricted_mode: Option<bool>,
    pub resume: Option<String>,
    pub resume_session_at: Option<String>,
    /// What the create route's untyped body held where a typed option
    /// couldn't ([`create_options::OddTypes`]).
    #[serde(skip)]
    pub odd: create_options::OddTypes,
    #[serde(skip)]
    pub runtime: RuntimeOptions,
}

#[derive(Clone, Debug, Default)]
pub struct RuntimeOptions {
    /// Explicit `claude` binary (else the SDK's own, `claudius_agent::binary::locate`).
    pub claude_bin: Option<PathBuf>,
    /// Replaces the inherited process env for the CLI (account profiles).
    pub env_override: Option<HashMap<String, String>>,
}

/// `PermissionDecision` from the permission route.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PermissionDecision {
    AllowOnce,
    AllowAlwaysSession,
    AllowAlwaysSave { destination: String },
    Deny { message: Option<String> },
}

/// `PlanDecision`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlanDecision {
    Accept {
        #[serde(default, rename = "editedPlan")]
        edited_plan: Option<String>,
        /// CC 2.1.328 — `"auto"` executes the plan in auto mode unless
        /// `disableAutoMode` or the model's catalog row refuses it.
        #[serde(default)]
        mode: Option<String>,
    },
    Reject {
        #[serde(default)]
        message: Option<String>,
    },
}

#[derive(Clone, Debug, Default)]
pub struct SendOptions {
    /// `opts.uuid`: any JS value (the `input` route forwards the posted one).
    pub uuid: Option<Value>,
    pub slash: bool,
    pub priority_now: bool,
    pub inline_pastes: Vec<String>,
}

/// A message for [`Session::submit`], its fields as the `input` route's body
/// holds them.
pub struct NewMessage<'a> {
    pub text: &'a Value,
    pub images: Option<&'a Value>,
    pub uuid: Value,
    pub slash: bool,
    pub from_suggestion: bool,
    pub from_goal: bool,
    /// Queue it even when it could be sent.
    pub force_queue: bool,
    pub inline_pastes: Vec<String>,
}

/// What [`Session::submit`] did with a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submitted {
    Queued,
    Sent,
    /// The session took nothing ([`Session::send_input_value`]'s `Ok(false)`).
    NotTaken,
}

/// Runs on a started session before anyone else can reach it.
pub(crate) type OnStarted = Box<dyn FnOnce(&Session) + Send>;

/// [`Session::order`], held.
type Ordered<'a> = MutexGuard<'a, ()>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnStatus {
    Running,
    Idle,
    NeedsInput,
}

impl TurnStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TurnStatus::Running => "running",
            TurnStatus::Idle => "idle",
            TurnStatus::NeedsInput => "needs_input",
        }
    }
}

struct PendingPermission {
    tx: oneshot::Sender<PermissionResult>,
    meta: Value,
    input: Value,
    tool_name: String,
    suggestions: Option<Value>,
}
struct PendingAsk {
    tx: oneshot::Sender<PermissionResult>,
    tool_use_id: Option<Value>,
    questions: Vec<Value>,
}
struct PendingPlan {
    tx: oneshot::Sender<PermissionResult>,
    tool_use_id: Option<Value>,
    plan: String,
    raw: Value,
    /// The subagent that wrote it. Its answer is about that one only, and
    /// leaves the chat's own mode and plan as they are (GF790).
    agent_id: Option<Value>,
}
struct PendingElicitation {
    tx: oneshot::Sender<Value>,
    meta: Value,
}

/// How long the queue waits for the turn of a message the CLI still holds
/// (GF676). A cancelled one gets none.
const NEXT_TURN: std::time::Duration = std::time::Duration::from_secs(10);

/// `MAX_INNER_MESSAGES`: a subagent's conversation is capped per task (the
/// oldest dropped) so a marathon run can't bloat its row.
const MAX_INNER_MESSAGES: usize = 500;

/// `TASK_PERSIST_THROTTLE_MS`: the hot-path (inner message, progress) write
/// cadence per task; state transitions always write.
const TASK_PERSIST_THROTTLE_MS: i64 = 2_000;

/// `meta.status === "running" || meta.status === "pending"`.
fn task_is_live(m: &TaskEntry) -> bool {
    m.status == "running" || m.status == "pending"
}

struct Sub {
    id: u64,
    tx: EventTx,
}

/// To one tab: the events every tab gets and the replay buffer keeps, shared
/// (GF880).
type EventTx = mpsc::UnboundedSender<Arc<Value>>;

fn send_to(tx: &EventTx, ev: Value) {
    let _ = tx.send(Arc::new(ev));
}

#[derive(Default)]
struct State {
    buffer: ReplayBuffer,
    /// Every message sent, those the buffer no longer holds too.
    sent: Sent,
    subs: Vec<Sub>,
    next_sub_id: u64,
    holder_id: Option<String>,

    has_query: bool,
    /// Why the CLI couldn't be launched ([`Session::spawn_failed`]).
    launch_error: Option<String>,
    /// The start ended before any CLI, on a folder that is gone or silent.
    folder_failed: bool,
    done: bool,
    is_replaying: bool,
    /// What is replayed came after the list as it was, so after the user's
    /// edits too ([`Session::resync_from_disk`]).
    replays_news: bool,
    /// CC 2.1.301 — the resumed transcript's JSONL, as found on disk by
    /// [`crate::resumed_transcript::find_resumed_transcript_path`] during
    /// `start()`. `None` for fresh sessions and when no candidate exists.
    resumed_transcript_file: Option<String>,
    /// CC 2.1.327 — the "earlier messages couldn't be loaded" line placed
    /// above the replayed history when the resumed JSONL is cut.
    resume_gap: Option<ResumeGap>,
    turn_in_flight: bool,
    /// The user's message started this turn (or will start the next one);
    /// otherwise the CLI did: a loop, a scheduled prompt, a finished
    /// background task.
    turn_is_theirs: bool,
    /// The user sent a message while a turn ran.
    sent_mid_turn: bool,
    last_status: Option<(TurnStatus, usize)>,

    title: Option<String>,
    /// CC 2.1.309 — a title set through `rename()` whose SDK `renameSession`
    /// failed (no transcript yet) and that the engine didn't take either.
    /// Re-sent at the next turn boundary so the CLI, `--resume` and other
    /// sessions see the user's name instead of a generated one
    /// (`flushPendingTitleMirror`).
    pending_title_mirror: Option<String>,
    /// CC 2.1.348 — "Fixed a session rename … sometimes reverting to the old
    /// name". Bumped when a rename persists and again when it lands, and when
    /// `send_fresh_title` adopts a moved title, so a title lookup
    /// (`send_fresh_title` on every subscribe, or the start-up load) that
    /// began before the newer title landed can tell its result is stale and
    /// doesn't overwrite — and re-broadcast — the old name.
    title_seq: u64,
    /// `this.model` as the text the SDK would print it as (a falsy value
    /// reads `""`), which every Rust reader of the model takes.
    model: Option<String>,
    /// `this.model` itself when it isn't a string: the create body's
    /// (S27d) or `setModel`'s (U21c1a), handed back as it came by
    /// [`State::model_value`]. Cleared by every other model write.
    model_raw: Option<Value>,
    sdk_model: Option<String>,
    permission_mode: String,
    /// `permissionModeSeq`: bumped on every `permission_mode` write after
    /// construction, so a switch whose engine call was overtaken by plan
    /// acceptance (which writes the mode outside the switch chain) neither
    /// rolls it back on a refusal (CC 2.1.314) nor records its own mode
    /// over it (CC 2.1.317).
    permission_mode_seq: u64,
    /// Whether the user picked the mode, in the mode selector or by
    /// accepting a plan.
    permission_mode_picked: bool,
    /// Claude switched to plan mode itself: the CLI said so, and the chat's
    /// own mode doesn't show it (GF779).
    planning: bool,
    /// `appliedEffort`: the effort the next request will send, as the CLI's
    /// `get_settings` last reported it. `None` = not read yet (`undefined`),
    /// `Some(null)` = no effort parameter.
    applied_effort: Option<Value>,
    /// `appliedEffortSeq`: bumped per refresh so an older, slower
    /// `get_settings` reply can't overwrite a newer one.
    applied_effort_seq: u64,
    /// `agent`: the main-thread agent (SDK `Options.agent`). Starts as the
    /// create option; `set_agent` flips it mid-session.
    agent: Option<String>,
    /// Effective advisor (`advisorModel`) — `system:init` doesn't carry it,
    /// so it's cached from settings at start and tracked through
    /// `set_advisor_model`.
    advisor_model: Option<String>,
    /// When the advisor turns off under this session's environment
    /// ([`crate::advisor::off_at`]); `None`: it stays.
    advisor_off_at: Option<i64>,
    /// The last notice about settings files the CLI doesn't use.
    settings_notice: Option<String>,
    last_cwd_broadcast: Option<String>,
    /// The folder of the CLI's first `system/init`.
    root: Option<String>,
    tips: Value,
    /// CC 2.1.332 — normalized `spinnerVerbs` from user/project/local/managed
    /// settings, cached at `start()` and sent on each subscriber's `tips` frame.
    spinner_verbs: Option<Value>,
    /// CC 2.1.331 — managed `allowManagedPermissionRulesOnly`, cached at `start()`.
    managed_rules_only: bool,
    /// CC 2.1.330 — per-transcript `uuid → ForkedFrom` cache read once before
    /// replaying a forked session.
    fork_lineage: HashMap<String, Arc<HashMap<String, crate::fork_lineage::ForkedFrom>>>,
    queue_dispatch_asap: bool,

    pending_permissions: IndexMap<String, PendingPermission>,
    /// CC 2.1.323 `userRejectedToolUseIds`: tool-use ids the user denied
    /// from the permission card (or a rejected plan), waiting for their error
    /// `tool_result` to be re-stamped `user-rejected` ("Not run · rejected").
    user_rejected_tool_use_ids: UserRejectedIds,
    pending_asks: IndexMap<String, PendingAsk>,
    pending_plans: IndexMap<String, PendingPlan>,
    pending_elicitations: IndexMap<String, PendingElicitation>,

    latest_user_prompt: Option<Value>,
    latest_user_prompt_at: f64,
    latest_init: Option<Value>,
    /// The `commands_changed` that stands in for it until then
    /// ([`Session::offer_commands`]).
    first_commands: Option<Arc<Value>>,
    /// `pluginLoadErrors`: the newest `system/init`'s `plugin_errors`.
    plugin_load_errors: Vec<Value>,
    latest_todos: Option<Vec<Value>>,
    /// How many times the list was cleared.
    todo_clears: u64,
    /// The event being broadcast gave a to-do its real id.
    todo_ids_moved: bool,
    /// `latestTodosSnapshotAt`: the newest list write's time. Older
    /// writes (a pre-clear replay) bounce off it.
    latest_todos_at: f64,
    /// TaskCreate `tool_use_id`s awaiting their result.
    pending_task_creates: HashSet<String>,
    /// `lastRecapAt`: when the last recap started (the multi-tab dedupe).
    last_recap_at: Option<i64>,
    /// `recapAbort`: cancels the in-flight recap (a new turn, a newer recap).
    recap_abort: Option<CancellationToken>,
    /// `sawUserInput`: a prompt went through `send_input` in this process.
    /// Gates the feedback nudge.
    saw_user_input: bool,
    /// The feedback nudge's throttle and roll; `None` is the process-wide
    /// [`FeedbackSurvey::global`](crate::feedback_survey::FeedbackSurvey::global).
    feedback_survey: Option<Arc<crate::feedback_survey::FeedbackSurvey>>,
    /// `surveyApiProvider` (CC 2.1.319): `accountInfo().apiProvider`, asked
    /// once per session; `Some(None)` when it isn't known.
    survey_api_provider: Option<Option<String>>,
    /// `ultrathinkDisabled` (CC 2.1.316): `CLAUDE_CODE_DISABLE_ULTRATHINK` in
    /// the engine's env, resolved at `start()`; the keyword is then plain text.
    ultrathink_disabled: bool,
    /// `askUnansweredSupported` (SDK 0.3.312): the newest `system/init` had
    /// the `ask_user_question_unanswered_v1` capability.
    ask_unanswered_supported: bool,
    /// TaskList `tool_use_id`s awaiting their result.
    pending_task_lists: HashSet<String>,
    /// A live TaskList result rebuilt the list this turn.
    todos_rebuilt_from_task_list_this_turn: bool,
    /// Non-todo tool uses since the model last touched the list.
    tool_uses_since_todo_touch: u32,
    fired_mid_turn_todo_reminder_this_turn: bool,
    /// User turns since the last TodoWrite (the stale-TodoWrite nudge).
    turns_since_todo_write: u32,
    /// Turns that ended with open items and no progress (more done, or a
    /// shorter list) against the previous turn end's counts below.
    turns_todos_no_progress: u32,
    last_todos_done_count: usize,
    last_todos_total_count: usize,
    /// The list is flagged stale (`session_snapshot.todosStale`).
    todos_stale: bool,
    /// `manualTodoOverrides`: the user's per-item edits (`completed` /
    /// `pending` / `in_progress` / `deleted`) by todo id, until the model
    /// touches that id. In insertion order; persisted in JS key order.
    manual_todo_overrides: IndexMap<String, &'static str>,
    /// `(cwd, id)` for the database writes made under the lock (overrides,
    /// task rows); `None` (no persistence) in unit tests.
    state_key: Option<(String, String)>,
    /// `taskMetaById`: subagent / background tasks by SDK task id.
    task_meta: IndexMap<String, TaskEntry>,
    /// The newest `run_id` seen of each task; a later run's sorts higher.
    task_runs: HashMap<String, String>,
    /// `lastTaskEventAt`: the last task event or subagent message (ms, see
    /// [`Session::has_live_background_agents`]).
    last_task_event_at: i64,
    /// `subagentMsgsByToolUseId`: `{at?, message}` envelopes of each
    /// subagent's conversation, by parent Task `tool_use_id`.
    subagent_msgs: HashMap<String, Vec<Value>>,
    /// Those of them that are only in the database, with the task they are
    /// saved under: its subagent is done.
    saved_msgs: HashMap<String, String>,
    /// `taskPersistThrottleAt`: last write per task id (ms).
    task_persist_throttle_at: HashMap<String, i64>,
    /// The clock (`Date.now`) of the throttle and of `last_task_event_at`;
    /// `None` = the wall clock. Tests pin it.
    task_clock: Option<fn() -> i64>,
    recent_denials: Vec<Value>,

    goal: SessionGoal,
    goal_announced: bool,
    /// `transcriptDirChecked`: [`Session::warn_if_transcript_dir_broken`]
    /// runs once per Session.
    transcript_dir_checked: bool,
    /// The session's all-time usage totals (`usageTotals`).
    usage_totals: UsageTotals,
    /// The SDK's cumulative counters as last seen for this CLI process,
    /// seeded with the checkpoint it restores (`sdkLastCumulative`).
    sdk_last_cumulative: SdkCumulative,

    queue: Vec<QueuedRow>,
    queue_loaded: bool,
    /// `sdkQueuedTurns`: a JS number (`Math.floor` of what the CLI sent).
    sdk_queued_turns: f64,

    reminders: crate::reminders::ReminderQueue,
    /// `pending-bash-output`: `!` results the next prompt carries.
    bash_output: Vec<untaken::BashOutput>,
    /// Handed to the CLI, which hasn't started on them yet ([`untaken`]).
    untaken: Vec<untaken::Untaken>,
    /// Created with `persistSession: false`.
    ephemeral: bool,
    /// `scheduledLoops` and its pending maps (`trackScheduledLoops`).
    loops: crate::session_loops::LoopTracker,
    /// Those of a terminal on the same transcript.
    loops_elsewhere: crate::session_loops::LoopTracker,
    /// What another program does with the same chat.
    elsewhere: elsewhere::Elsewhere,
    /// `recentReadPaths`: every file the model has Read this session, in
    /// first-read order. Never pruned; re-seeded after each compaction.
    recent_read_paths: indexmap::IndexSet<String>,
    /// What Claude has seen of each file, for the re-seed.
    read_times: crate::read_paths::ReadTimes,
    /// The folder the `!` shell was last in.
    bash_folder: Option<String>,
    mid_turn_reminders: crate::reminders::ReminderQueue,
    /// `postWriteSnapshots`: post-Edit/Write hashes for the
    /// linter-modified-file reminder.
    post_write_snapshots: crate::reminders::PostWriteSnapshots,
    last_seen_local_date: Option<String>,
    plan_awaiting_verify: bool,
    /// The calls that count, by [`prompt_events::budget_kind`]: their
    /// `tool_use_id`s.
    tool_budget_used: [HashSet<String>; 2],
    /// `thinkingReplayRecoveryScheduled`: one auto-recovery per query
    /// lifetime, however often the 400 is surfaced.
    thinking_replay_recovery_scheduled: bool,
    /// That recovery is under way: the queue waits for the rebuilt chat, and
    /// new messages join it.
    recovering: bool,
    /// What the user sent for the running turn, its opener first, and what
    /// the CLI still holds ([`recovery`]).
    turn_inputs: Vec<recovery::TurnInput>,
    /// Interrupted: the running turn's end is no failure.
    stopped: bool,
    /// The overload / long-context / auth / token-expiry nudges.
    nudges: crate::detectors::Nudges,
    /// `activeProfileExpiresAt`: the token expiry of the profile the session
    /// runs under (set at start, [`crate::account_pinning`]).
    active_profile_expires_at: Option<f64>,
    /// `accountProfileId` / `accountProfileLabel` / `accountDriftFromActive`
    /// (pinned at start; [`Session::refresh_account_drift`]).
    account_pin: crate::account_drift::AccountPin,
    /// `envOverride`: the CLI's environment under that profile, frozen at
    /// start (the recap runs under it too); `None` without a profile.
    account_env: Option<HashMap<String, String>>,
    /// `accountAutoRotated`: this session already rotated the active profile
    /// on a rate-limit wall.
    account_auto_rotated: bool,
    /// What `start()` threw (the JS error's `name` and `message`), for
    /// `SessionManager::create` to fail with ([`Session::take_start_error`]).
    start_error: Option<(&'static str, String)>,
    /// The session's notification-bus calls, queued in order
    /// ([`crate::session_notify`]); a bare state has none.
    bus: crate::session_notify::BusFeed,
    /// `diedOnItsOwn`: set by [`Session::end`] when the CLI had already gone
    /// on its own, so [`Session::is_dead`] stays true past the abort
    /// (CC 2.1.311).
    died_on_its_own: bool,
    /// Ended by [`State::crash`], which has said so.
    crashed: bool,
    /// `sawLiveInit`: this instance's CLI sent a live (not replayed)
    /// `system/init`, i.e. it came up ([`Session::came_up_live`]).
    saw_live_init: bool,
}

impl State {
    /// `this.model` as JS holds it: the raw value when it isn't a string,
    /// else the string, `Null` for none (`undefined`).
    fn model_value(&self) -> Value {
        match (&self.model_raw, &self.model) {
            (Some(raw), _) => raw.clone(),
            (None, Some(m)) => Value::String(m.clone()),
            (None, None) => Value::Null,
        }
    }

    /// `this.model ?? this.sdkModel` as the catalog lookups take it. A model
    /// that isn't a string reads `""`: `findModelInfo`'s `===` matches no
    /// row for it (its text could), and an empty id has none either.
    fn effective_model(&self) -> Option<String> {
        if self.model_raw.is_some() {
            return Some(String::new());
        }
        self.model.clone().or_else(|| self.sdk_model.clone())
    }

    /// `this.agent ? { agent } : {}`: an empty name counts as none.
    fn truthy_agent(&self) -> Option<&str> {
        self.agent.as_deref().filter(|a| !a.is_empty())
    }

    /// `resumedTranscriptPath()`: the file `start()` found on disk, with the
    /// home shortened to `~`, for display only.
    fn resumed_transcript_path(&self) -> Option<String> {
        self.resumed_transcript_file
            .as_deref()
            .map(crate::resumed_transcript::display_path)
    }

    fn has_active_foreground_subagents(&self) -> bool {
        self.task_meta
            .values()
            .any(|m| m.is_backgrounded != Some(true) && m.ambient != Some(true) && task_is_live(m))
    }

    /// CC 2.1.347 — pending prompts Claude is actually waiting on (excludes
    /// `nonBlocking` auto-mode asks offered after the turn ended).
    fn has_blocking_user_prompts(&self) -> bool {
        self.pending_permissions
            .values()
            .any(|p| p.meta.get("nonBlocking") != Some(&Value::Bool(true)))
            || !self.pending_asks.is_empty()
            || !self.pending_plans.is_empty()
            || !self.pending_elicitations.is_empty()
    }

    fn has_pending_user_prompts(&self) -> bool {
        !self.pending_permissions.is_empty()
            || !self.pending_asks.is_empty()
            || !self.pending_plans.is_empty()
            || !self.pending_elicitations.is_empty()
    }

    /// CC 2.1.347 — true when a new message can go straight to the SDK: no
    /// turn or foreground subagent running and no blocking prompt open.
    fn is_idle_for_dispatch(&self) -> bool {
        !self.has_blocking_user_prompts()
            && !self.turn_in_flight
            && !self.has_active_foreground_subagents()
    }

    /// Claude at work with no turn under way: a turn the CLI started itself
    /// (GF676), or one for a message it had waiting. `session_state_changed`,
    /// from a CLI that sends it, ends one whose `result` never comes.
    fn note_own_turn(&mut self, m: &Value) {
        let field = |k: &str| m.get(k).and_then(Value::as_str);
        let works = match field("type") {
            // The CLI's own words (`<synthetic>`) can come between turns.
            Some("assistant") => m["message"]["model"] != "<synthetic>",
            Some("stream_event") => m["event"]["type"] == "message_start",
            Some("system") => {
                if field("subtype") == Some("session_state_changed")
                    && field("state") == Some("idle")
                    && !self.turn_is_theirs
                {
                    self.turn_in_flight = false;
                    self.broadcast_turn_status_if_changed();
                }
                false
            }
            _ => false,
        };
        let subagent = m.get("parent_tool_use_id").is_some_and(js::truthy);
        if works && !subagent && !self.turn_in_flight {
            if !self.turn_is_theirs {
                self.turn_inputs.clear();
            }
            self.turn_in_flight = true;
            self.broadcast_turn_status_if_changed();
        }
    }

    fn status(&self) -> TurnStatus {
        if self.has_blocking_user_prompts() {
            return TurnStatus::NeedsInput;
        }
        if self.turn_in_flight || self.has_active_foreground_subagents() {
            return TurnStatus::Running;
        }
        // CC 2.1.347 — a docked non-blocking ask only reads `needs_input` when
        // nothing is running: a message sent while it's up reads `running`.
        if self.has_pending_user_prompts() {
            return TurnStatus::NeedsInput;
        }
        TurnStatus::Idle
    }

    /// `hasActiveSubagents() || countActiveBackgroundTasks() > 0`.
    fn has_active_background_work(&self) -> bool {
        self.task_meta
            .values()
            .any(|m| m.ambient != Some(true) && task_is_live(m))
    }

    fn background_tasks(&self) -> usize {
        self.task_meta
            .values()
            .filter(|m| {
                m.is_backgrounded == Some(true) && m.ambient != Some(true) && task_is_live(m)
            })
            .count()
    }

    fn broadcast_turn_status_if_changed(&mut self) {
        let next = (self.status(), self.background_tasks());
        if self.last_status == Some(next) {
            return;
        }
        self.last_status = Some(next);
        let ev = self.turn_status();
        self.broadcast(ev);
    }

    fn turn_status(&self) -> Value {
        json!({"type": "turn_status", "status": self.status().as_str(),
            "backgroundTasks": self.background_tasks()})
    }

    fn prompt_settled(&mut self, kind: &str, request_id: &str) {
        self.broadcast(json!({"type": "prompt_settled", "kind": kind, "requestId": request_id}));
    }

    fn usage_totals(&self) -> UsageTotals {
        self.usage_totals.clone()
    }

    fn queue_event(&self, session_id: &str) -> Value {
        json!({
            "type": "queue:updated",
            "sessionId": session_id,
            "queue": self.queue.iter().map(QueuedRow::meta).collect::<Vec<_>>(),
            "sdkQueuedTurns": crate::js_num(self.sdk_queued_turns),
        })
    }

    fn has_counted(&self, id: &str) -> bool {
        self.tool_budget_used.iter().any(|used| used.contains(id))
    }

    /// A call that was denied after all doesn't use up a limit.
    fn uncount_call(&mut self, id: &str) {
        for used in &mut self.tool_budget_used {
            used.remove(id);
        }
    }

    fn fan_out(&mut self, ev: &Arc<Value>) {
        self.subs.retain(|s| s.tx.send(ev.clone()).is_ok());
    }

    /// The `recentDenials` ring (newest last, capped at 20).
    fn push_denial(&mut self, denial: Value) {
        self.recent_denials.push(denial);
        if self.recent_denials.len() > RECENT_DENIALS_CAP {
            let n = self.recent_denials.len() - RECENT_DENIALS_CAP;
            self.recent_denials.drain(..n);
        }
    }

    /// `broadcast()` — stamp, buffer, capture derived state, fan out.
    fn broadcast(&mut self, mut ev: Value) {
        if ev_type(&ev) == "sdk" && ev.get("at").is_none_or(Value::is_null) {
            ev["at"] = json!(now_ms());
        }
        let ev = Arc::new(ev);
        if should_buffer_event(&ev) {
            self.sent.note(&ev);
            self.buffer.push(ev.clone());
        }
        self.capture_snapshot_state(&ev);
        self.capture_task_state(&ev);
        if ev_type(&ev) == "sdk"
            && let Some(m) = ev.get("message")
            && m.get("type").and_then(Value::as_str) == Some("system")
        {
            let sub = m.get("subtype").and_then(Value::as_str).unwrap_or("");
            if sub == "init" {
                if let Some(model) = m
                    .get("model")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    self.sdk_model = Some(model.to_owned());
                }
                self.latest_init = Some(events::init_snapshot(m));
                self.ask_unanswered_supported = m
                    .get("capabilities")
                    .and_then(Value::as_array)
                    .is_some_and(|c| c.iter().any(|c| c == "ask_user_question_unanswered_v1"));
                self.plugin_load_errors =
                    crate::plugins::plugin_error_array(m.get("plugin_errors"));
            }
            if sub == "commands_changed" {
                let names = events::command_names_from_changed(m.get("commands"));
                if !names.is_empty() {
                    match self.latest_init.as_mut() {
                        Some(init) => init["slashCommands"] = Value::Array(names),
                        None => self.first_commands = Some(ev.clone()),
                    }
                }
            }
            // The token-expiry nudge goes out from inside this broadcast, as
            // in TS: buffered after the init, but fanned out before it.
            if sub == "init"
                && !self.is_replaying
                && let Some(nudge) = self
                    .nudges
                    .note_token_expiring_at_startup(self.active_profile_expires_at, now_ms() as f64)
            {
                self.broadcast(nudge);
            }
            if sub == "permission_denied" {
                if let Some(id) = m.get("tool_use_id").and_then(Value::as_str) {
                    let id = id.to_owned();
                    self.uncount_call(&id);
                }
                // `??` keeps any non-null value as sent; a non-number `at` is now.
                let field = |k: &str| m.get(k).filter(|v| !v.is_null()).cloned();
                let tool = field("tool_name").unwrap_or_else(|| json!("(unknown)"));
                let reason = field("decision_reason_type")
                    .or_else(|| field("decision_reason"))
                    .unwrap_or_else(|| json!("unknown"));
                let at = ev.get("at").filter(|a| a.is_number()).cloned();
                let at = at.unwrap_or_else(|| json!(now_ms()));
                self.push_denial(json!({"toolName": tool, "reasonType": reason, "at": at}));
            }
        }
        self.fan_out(&ev);
        if std::mem::take(&mut self.todo_ids_moved) {
            self.broadcast_todos();
        }
        // `notificationBus.recordSessionEvent`, once the subscribers have it.
        let bg = || self.has_active_background_work();
        self.bus
            .record(&ev, self.subs.len(), self.title.as_deref(), bg);
    }

    /// `captureSnapshotState`: derived state a late subscriber needs even
    /// when the replay window has sliced off the event that set it — the
    /// latest user prompt and the to-do list (TodoWrite / TaskCreate /
    /// TaskUpdate / TaskList, with the `latest_todos_at` cutoff) — plus the
    /// mid-turn to-do reminder and the worktree heuristic on replayed edits.
    fn capture_snapshot_state(&mut self, ev: &Value) {
        if ev_type(ev) != "sdk" {
            return;
        }
        let Some(m) = ev.get("message") else { return };
        if m.get("parent_tool_use_id").is_some_and(js::truthy) {
            return;
        }
        // The envelope's `at` (disk replay pre-sets it from the JSONL
        // `timestamp`), else now.
        let at = ev
            .get("at")
            .and_then(Value::as_f64)
            .filter(|f| f.is_finite())
            .unwrap_or(now_ms() as f64);
        let content = m.get("message").and_then(|x| x.get("content"));
        match m.get("type").and_then(Value::as_str) {
            Some("user") => {
                // `text && m.uuid`: any truthy uuid, kept as sent.
                if let (Some(text), Some(uuid)) = (
                    extract_user_prompt_text(content),
                    m.get("uuid").filter(|u| js::truthy(u)),
                ) {
                    let prev = if self.latest_user_prompt.is_some() {
                        self.latest_user_prompt_at
                    } else {
                        f64::NEG_INFINITY
                    };
                    if at >= prev {
                        // CC 2.1.334 — unwrap CLI `<pasted_content>` tags for
                        // the snapshot user bubble only (display only;
                        // `extract_user_prompt_text` keeps them for replay).
                        let display = crate::user_prompt::strip_pasted_content_tags(&text);
                        self.latest_user_prompt =
                            Some(json!({"uuid": uuid, "text": display, "at": crate::js_num(at)}));
                        self.latest_user_prompt_at = at;
                    }
                }
                for raw in content.and_then(Value::as_array).into_iter().flatten() {
                    self.capture_tool_result(raw, at);
                }
            }
            Some("assistant") => {
                for block in content.and_then(Value::as_array).into_iter().flatten() {
                    self.capture_tool_use(block, at);
                }
            }
            _ => {}
        }
    }

    /// A top-level `tool_result`: a TaskList result rebuilds the list from
    /// the SDK's own store; a TaskCreate result swaps the temp
    /// `tool_use_id` for the real task id.
    fn capture_tool_result(&mut self, raw: &Value, at: f64) {
        if raw.get("type").and_then(Value::as_str) != Some("tool_result") {
            return;
        }
        // Only string ids are ever registered, so any other truthy id misses.
        let Some(tool_use_id) = raw
            .get("tool_use_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            return;
        };
        let is_error = raw.get("is_error").is_some_and(js::truthy);
        if self.pending_task_lists.remove(tool_use_id) {
            if is_error {
                return;
            }
            let Some(parsed) = todos::parse_task_list_result(Some(&tool_result_text(raw))) else {
                return; // unknown shape: leave the list alone
            };
            // A pre-clear TaskList replayed from disk must not resurrect a
            // cleared list; a live one (now) beats any disk cutoff.
            if at < self.latest_todos_at {
                return;
            }
            self.latest_todos = Some(parsed);
            self.latest_todos_at = at;
            // A read, not a fresh assertion per id: the user's edits still
            // win over the rebuilt view.
            self.apply_manual_todo_overrides();
            self.mark_todos_touched_this_turn();
            // Live only: a replayed rebuild must not suppress the first live
            // turn's all-completed clear.
            if !self.is_replaying {
                self.todos_rebuilt_from_task_list_this_turn = true;
            }
            return;
        }
        if !self.pending_task_creates.remove(tool_use_id) {
            return;
        }
        if is_error {
            if let Some(list) = self.latest_todos.as_mut() {
                list.retain(|t| !todo_has_id(t, tool_use_id));
            }
            return;
        }
        if let (Some(real_id), Some(list)) = (
            todos::task_create_real_id(&tool_result_text(raw)),
            self.latest_todos.as_mut(),
        ) {
            // The clients read the id from a JSON result only, and the CLI
            // answers with a sentence: they keep the temp id, which no later
            // update names (GF483).
            self.todo_ids_moved = !self.is_replaying;
            for t in list.iter_mut().filter(|t| todo_has_id(t, tool_use_id)) {
                t["id"] = json!(real_id);
            }
            // An edit made before the result landed (keyed by the temp id)
            // follows the item to its real id. Moved on replay too; only
            // the live move is persisted.
            if let Some(status) = self.manual_todo_overrides.shift_remove(tool_use_id) {
                self.manual_todo_overrides.insert(real_id, status);
                if !self.is_replaying {
                    self.persist_todo_overrides();
                }
            }
        }
    }

    /// An assistant `tool_use` block.
    fn capture_tool_use(&mut self, block: &Value, at: f64) {
        if block.get("type").and_then(Value::as_str) != Some("tool_use") {
            return;
        }
        let name = block.get("name").and_then(Value::as_str).unwrap_or("");
        let input = block.get("input");
        let is_todo_tool = matches!(name, "TodoWrite" | "TaskCreate" | "TaskUpdate" | "TaskList");
        // Mid-turn staleness: live only, open items only, once per turn
        // until the model touches the list again.
        if !self.is_replaying && !is_todo_tool && !self.fired_mid_turn_todo_reminder_this_turn {
            self.tool_uses_since_todo_touch += 1;
            if self.tool_uses_since_todo_touch >= todos::TODOS_MIDTURN_TOOLUSE_THRESHOLD
                && todos::open_todo_count(self.latest_todos.as_deref()) > 0
            {
                let body = todos::todos_mid_turn_reminder_body(
                    self.latest_todos.as_deref().unwrap_or(&[]),
                );
                self.mid_turn_reminders.push(&body);
                self.fired_mid_turn_todo_reminder_this_turn = true;
            }
        }
        let block_id = block.get("id").and_then(Value::as_str);
        match name {
            // The PreToolUse hook flags a worktree live, but doesn't re-fire
            // when a session is rebuilt from disk; the replayed edits do.
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
                let target = input
                    .and_then(|i| i.get("file_path").filter(|v| v.is_string()))
                    .or_else(|| input.and_then(|i| i.get("notebook_path")))
                    .and_then(Value::as_str);
                // ("" is falsy in TS; it has no worktree root here either.)
                if let Some(wt) = target.and_then(worktree_root_from_path) {
                    self.broadcast_cwd(&wt, "worktree");
                }
            }
            // A full replacement (the legacy tool).
            "TodoWrite" => {
                if let Some(list) = input.and_then(|i| i.get("todos")).and_then(Value::as_array)
                    && at >= self.latest_todos_at
                {
                    // CC 2.1.336 (`objectTodoItems`): non-object items
                    // (`todos: [null, …]`) are dropped.
                    let list: Vec<Value> = list.iter().filter(|t| t.is_object()).cloned().collect();
                    self.latest_todos = Some(list.clone());
                    self.latest_todos_at = at;
                    // The model asserted these ids afresh: its word wins. (TS
                    // skips `""`, which never has an override.)
                    for id in list.iter().filter_map(|e| e.get("id")?.as_str()) {
                        self.clear_manual_todo_override_for(id);
                    }
                }
                // Any TodoWrite rearms the stale-TodoWrite counter, replayed
                // ones included.
                self.turns_since_todo_write = 0;
                self.mark_todos_touched_this_turn();
            }
            // A pending entry under the temp `tool_use_id`; the result
            // carries the real id.
            "TaskCreate" if block_id.is_some() => {
                let id = block_id.unwrap_or_default();
                if at < self.latest_todos_at
                    || self.pending_task_creates.contains(id)
                    || self
                        .latest_todos
                        .as_ref()
                        .is_some_and(|l| l.iter().any(|t| todo_has_id(t, id)))
                {
                    return;
                }
                let str_field = |k: &str| input.and_then(|i| i.get(k)).and_then(Value::as_str);
                self.pending_task_creates.insert(id.to_owned());
                let mut entry = json!({
                    "id": id,
                    "content": str_field("subject").unwrap_or(""),
                    "status": "pending",
                });
                // `activeForm: undefined` drops out of every serialization.
                if let Some(a) = str_field("activeForm") {
                    entry["activeForm"] = json!(a);
                }
                self.latest_todos.get_or_insert_default().push(entry);
                self.latest_todos_at = at;
                self.mark_todos_touched_this_turn();
                self.clear_manual_todo_override_for(id);
            }
            // The result rebuilds the list (not cut off: a post-clear
            // TaskList is the SDK's truth, not a pre-clear replay).
            "TaskList" if block_id.is_some() => {
                self.pending_task_lists
                    .insert(block_id.unwrap_or_default().to_owned());
            }
            "TaskUpdate" if self.latest_todos.is_some() => {
                let str_field = |k: &str| input.and_then(|i| i.get(k)).and_then(Value::as_str);
                let Some(task_id) = str_field("taskId").filter(|t| !t.is_empty()) else {
                    return;
                };
                // From before the list as it is, or the user's tick (GF590).
                if self.is_replaying && at < self.latest_todos_at {
                    return;
                }
                let status = str_field("status");
                let subject = str_field("subject").filter(|s| !s.is_empty());
                let list = self.latest_todos.get_or_insert_default();
                if status == Some("deleted") {
                    list.retain(|t| !todo_has_id(t, task_id));
                } else {
                    for t in list.iter_mut().filter(|t| todo_has_id(t, task_id)) {
                        if let Some(st) = status.filter(|s| !s.is_empty()) {
                            t["status"] = json!(st);
                        }
                        if let Some(sub) = subject {
                            t["content"] = json!(sub);
                        }
                    }
                }
                self.mark_todos_touched_this_turn();
                self.clear_manual_todo_override_for(task_id);
            }
            _ => {}
        }
    }

    /// `markTodosTouchedThisTurn`: the model engaged the list, so the
    /// within-turn silence counters restart. (TS also sets
    /// `todosTouchedThisTurn`, which nothing reads.)
    fn mark_todos_touched_this_turn(&mut self) {
        self.tool_uses_since_todo_touch = 0;
        self.fired_mid_turn_todo_reminder_this_turn = false;
    }

    /// `setTodosStale`: flip the flag; only a change repaints (with the live
    /// list, so the flag-only snapshot doesn't wipe the client's).
    fn set_todos_stale(&mut self, stale: bool) {
        if self.todos_stale == stale {
            return;
        }
        self.todos_stale = stale;
        self.broadcast_todos();
    }

    fn broadcast_todos(&mut self) {
        let todos = self.latest_todos.clone().unwrap_or_default();
        self.broadcast(
            json!({"type": "session_snapshot", "todos": todos, "todosStale": self.todos_stale}),
        );
    }

    /// No list, an all-done one, or a clear: progress tracking restarts.
    fn reset_todo_progress(&mut self) {
        self.turns_todos_no_progress = 0;
        self.last_todos_done_count = 0;
        self.last_todos_total_count = 0;
    }

    /// The decision half of `maybeAutoSyncTodosOnTurnEnd` (a successful
    /// turn ended): which clear to run, if any. Resets the per-turn flags;
    /// with open items, counts a turn without progress (flag stale at
    /// [`todos::TODOS_STALE_FLAG_TURNS`], clear at
    /// [`todos::TODOS_STALE_CLEAR_TURNS`]) or un-stales on progress, and
    /// queues the `todos-current` reminder for the next turn. An all-done
    /// list clears, except in the turn a live TaskList rebuilt it.
    fn todos_turn_end(&mut self) -> Option<TodosClearReason> {
        let rebuilt = std::mem::take(&mut self.todos_rebuilt_from_task_list_this_turn);
        self.tool_uses_since_todo_touch = 0;
        self.fired_mid_turn_todo_reminder_this_turn = false;
        let Some(list) = self.latest_todos.clone().filter(|l| !l.is_empty()) else {
            self.reset_todo_progress();
            return None;
        };
        let is_done = |t: &&Value| t.get("status").and_then(Value::as_str) == Some("completed");
        let done = list.iter().filter(is_done).count();
        if done == list.len() {
            self.reset_todo_progress();
            return (!rebuilt).then_some(TodosClearReason::Completed);
        }
        let progressed =
            done > self.last_todos_done_count || list.len() < self.last_todos_total_count;
        self.last_todos_done_count = done;
        self.last_todos_total_count = list.len();
        if progressed {
            self.turns_todos_no_progress = 0;
            self.set_todos_stale(false);
        } else {
            self.turns_todos_no_progress += 1;
            if self.turns_todos_no_progress >= todos::TODOS_STALE_CLEAR_TURNS {
                return Some(TodosClearReason::Stale);
            }
            if self.turns_todos_no_progress >= todos::TODOS_STALE_FLAG_TURNS {
                self.set_todos_stale(true);
            }
        }
        // The whole list, done items included, so the model sees the state.
        self.queue_reminder(&todos::todos_current_reminder_body(&list));
        None
    }

    /// `applyManualTodoOverrides`: lay the user's edits over the list in
    /// place (`deleted` filters the item out, any other status replaces
    /// `status`). An override for an id the list lacks is kept but does
    /// nothing. Returns how many overrides took effect.
    fn apply_manual_todo_overrides(&mut self) -> usize {
        let Some(list) = self.latest_todos.as_mut() else {
            return 0;
        };
        let mut applied = 0;
        for (id, &status) in &self.manual_todo_overrides {
            if status == "deleted" {
                let before = list.len();
                list.retain(|t| !todo_has_id(t, id));
                applied += usize::from(list.len() != before);
                continue;
            }
            let mut hit = false;
            for t in list.iter_mut().filter(|t| todo_has_id(t, id)) {
                t["status"] = json!(status);
                hit = true;
            }
            applied += usize::from(hit);
        }
        applied
    }

    /// `clearManualTodoOverrideFor`: the model touched `item_id` live, so
    /// the user's edit for it is dropped (and the drop persisted, best
    /// effort). Never on replay: a surviving persisted override is by
    /// construction one the live model never engaged with, so a replayed
    /// touch predates it.
    fn clear_manual_todo_override_for(&mut self, item_id: &str) {
        if self.is_replaying && !self.replays_news
            || self.manual_todo_overrides.shift_remove(item_id).is_none()
        {
            return;
        }
        self.persist_todo_overrides();
    }

    /// `mergeSessionState({manualTodoOverrides})`, best effort, keys in the
    /// order `JSON.stringify` writes a JS object's (integer-like first).
    fn persist_todo_overrides(&self) {
        let Some((cwd, id)) = &self.state_key else {
            return;
        };
        let raw: Map<String, Value> = self
            .manual_todo_overrides
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        let ordered: Map<String, Value> = js::own_keys_order(&raw)
            .into_iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut patch = Map::new();
        patch.insert("manualTodoOverrides".into(), Value::Object(ordered));
        let _ = sessions_db::merge_session_state(cwd, id, patch);
    }

    /// Each turn's `system/init` names the folder the CLI is in by then, and
    /// the clients take it for the chat's own: after a `cd` the next message
    /// moved the chat to a folder the routes refuse (GF786). So every init
    /// says where the first one was. Returns the folder it named, when no
    /// `cwd_changed` has told the clients that Claude moved.
    fn keep_root(&mut self, msg: &mut Value) -> Option<String> {
        if msg.get("type")? != "system" || msg.get("subtype")? != "init" {
            return None;
        }
        let cwd = msg.get("cwd")?.as_str().filter(|c| !c.is_empty())?;
        let root = self.root.get_or_insert_with(|| cwd.to_owned());
        if root == cwd {
            return None;
        }
        let moved_to = cwd.to_owned();
        msg["cwd"] = json!(root);
        self.last_cwd_broadcast.is_none().then_some(moved_to)
    }

    /// `broadcastCwd`: a `cwd_changed` when the effective cwd moved, or on
    /// every real `cd` (CC 2.1.337: the client places file-link bases from
    /// `cd` events only).
    fn broadcast_cwd(&mut self, cwd: &str, source: &str) {
        if cwd.is_empty() || (self.last_cwd_broadcast.as_deref() == Some(cwd) && source != "cd") {
            return;
        }
        self.last_cwd_broadcast = Some(cwd.to_owned());
        self.broadcast(json!({"type": "cwd_changed", "cwd": cwd, "source": source}));
    }

    /// `captureTaskState`: subagent / background task state off the wire.
    /// Feeds `getStatus()` (a live foreground subagent keeps the session
    /// "running") and persists each task (with its subagent's
    /// conversation) for `task_snapshot`. A message with a truthy
    /// `parent_tool_use_id` is a subagent's: kept under that id, then a
    /// throttled write. Then the `task_*` system messages: started (write),
    /// progress (throttled write), updated / notification (write).
    fn capture_task_state(&mut self, ev: &Value) {
        if ev_type(ev) != "sdk" {
            return;
        }
        let Some(m) = ev.get("message") else { return };
        if let Some(parent) = m
            .get("parent_tool_use_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            // A subagent's own messages are activity for the reaper's
            // background-agent keepalive (CC 2.1.319).
            self.last_task_event_at = self.task_now();
            // `{at: event.at, message}`: an absent `at` drops out.
            let mut rec = Map::new();
            if let Some(at) = ev.get("at") {
                rec.insert("at".into(), at.clone());
            }
            rec.insert("message".into(), m.clone());
            let list = self.subagent_msgs_of(parent);
            list.push(Value::Object(rec));
            if list.len() > MAX_INNER_MESSAGES {
                list.drain(..list.len() - MAX_INNER_MESSAGES);
            }
            self.persist_task_for_tool_use(parent);
            return;
        }
        if m.get("type").and_then(Value::as_str) != Some("system") {
            return;
        }
        let Some(task_id) = m
            .get("task_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        // An event of an earlier run of a task that has started again must
        // not end the new one (GF706).
        if let Some(run) = m.get("run_id").and_then(Value::as_str) {
            match self.task_runs.get(task_id) {
                Some(newest) if run < newest.as_str() => return,
                _ => drop(self.task_runs.insert(task_id.to_owned(), run.to_owned())),
            }
        }
        self.last_task_event_at = self.task_now();
        // TS assigns these raw; only the SDK's own types are kept here.
        let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
        let truthy_text = |v: Option<&Value>| text(v).filter(|s| !s.is_empty());
        let flag = |v: Option<&Value>| v.filter(|v| !v.is_null()).map(js::truthy);
        let usage = |k: &str| {
            m.get("usage")
                .and_then(|u| u.get(k))
                .and_then(Value::as_f64)
        };
        let apply_usage = |meta: &mut TaskEntry| {
            if let Some(n) = usage("total_tokens") {
                meta.total_tokens = Some(n);
            }
            if let Some(n) = usage("tool_uses") {
                meta.tool_uses = Some(n);
            }
            if let Some(n) = usage("duration_ms") {
                meta.duration_ms = Some(n);
            }
        };
        match m.get("subtype").and_then(Value::as_str) {
            Some("task_started") => {
                let before = self.known_task(task_id);
                // Seeded from the start-of-life fields: a task backgrounded
                // from birth never gets a `task_updated` saying so.
                let meta = TaskEntry {
                    task_id: task_id.to_owned(),
                    tool_use_id: text(m.get("tool_use_id")),
                    description: text(m.get("description")),
                    task_type: text(m.get("task_type")),
                    workflow_name: text(m.get("workflow_name")),
                    status: "running".into(),
                    is_backgrounded: flag(m.get("is_backgrounded")),
                    spawn_depth: m.get("spawn_depth").and_then(Value::as_f64),
                    ambient: flag(m.get("ambient")),
                    ..Default::default()
                };
                let meta = match before {
                    Some(before) => self.task_again(before, meta),
                    None => meta,
                };
                self.task_meta.insert(task_id.to_owned(), meta);
                self.persist_task(task_id, false);
                self.broadcast_turn_status_if_changed();
            }
            Some("task_progress") => {
                let Some(meta) = self.task_meta.get_mut(task_id) else {
                    return;
                };
                if let Some(d) = truthy_text(m.get("description")) {
                    meta.description = Some(d);
                }
                if let Some(s) = truthy_text(m.get("summary")) {
                    meta.summary = Some(s);
                }
                apply_usage(meta);
                self.persist_task(task_id, true);
            }
            Some("task_updated") => {
                let Some(meta) = self.task_meta.get_mut(task_id) else {
                    return;
                };
                let patch = m.get("patch");
                let field = |k: &str| patch.and_then(|p| p.get(k));
                if let Some(s) = truthy_text(field("status")) {
                    meta.status = s;
                }
                if let Some(d) = truthy_text(field("description")) {
                    meta.description = Some(d);
                }
                if let Some(e) = truthy_text(field("error")) {
                    meta.error = Some(e);
                }
                if let Some(bg) = flag(field("is_backgrounded")) {
                    meta.is_backgrounded = Some(bg);
                }
                self.persist_task(task_id, false);
                self.broadcast_turn_status_if_changed();
            }
            Some("task_notification") => {
                self.known_task(task_id);
                let meta = self
                    .task_meta
                    .entry(task_id.to_owned())
                    .or_insert_with(|| TaskEntry {
                        task_id: task_id.to_owned(),
                        // `msg.status ?? "completed"`.
                        status: text(m.get("status")).unwrap_or_else(|| "completed".into()),
                        ..Default::default()
                    });
                if let Some(s) = truthy_text(m.get("status")) {
                    meta.status = s;
                }
                if let Some(s) = truthy_text(m.get("summary")) {
                    meta.summary = Some(s);
                }
                apply_usage(meta);
                if let Some(a) = flag(m.get("ambient")) {
                    meta.ambient = Some(a);
                }
                if let Some(links) = m.get("resource_links").filter(|v| !v.is_null()) {
                    meta.resource_links = Some(links.clone());
                }
                if let Some(r) = text(m.get("reason")) {
                    meta.reason = Some(r);
                }
                // SDK 0.3.337: an `unfinished_at_resume` close has no
                // `task_started` before it, so only this carries the type.
                if meta.task_type.is_none() {
                    meta.task_type = text(m.get("task_type"));
                }
                if let Some(f) = text(m.get("output_file")) {
                    meta.output_file = Some(f);
                }
                self.persist_task(task_id, false);
                self.broadcast_turn_status_if_changed();
            }
            _ => {}
        }
    }

    /// The task under `task_id`, from this process or as an earlier one saved
    /// it. A saved one is taken over with its conversation, so that a lone
    /// closing notice changes only what it says (GF706).
    fn known_task(&mut self, task_id: &str) -> Option<TaskEntry> {
        if let Some(meta) = self.task_meta.get(task_id) {
            return Some(meta.clone());
        }
        let (cwd, id) = self.state_key.as_ref()?;
        let mut saved = session_tasks_db::session_task(cwd, id, task_id)?;
        let earlier = std::mem::take(&mut saved.inner_messages);
        if let Some(tool) = &saved.tool_use_id {
            self.prepend_subagent_msgs(tool.clone(), earlier);
        }
        self.task_meta.insert(task_id.to_owned(), saved.clone());
        Some(saved)
    }

    /// A task that starts again under its old id: `now`, with what only the
    /// earlier run told, and with its conversation in front.
    fn task_again(&mut self, before: TaskEntry, now: TaskEntry) -> TaskEntry {
        if before.tool_use_id == now.tool_use_id {
            return now;
        }
        if let (Some(old), Some(new)) = (&before.tool_use_id, &now.tool_use_id) {
            // The task has the new id from now on.
            let earlier = std::mem::take(self.subagent_msgs_of(old));
            self.subagent_msgs.remove(old);
            self.prepend_subagent_msgs(new.clone(), earlier);
        }
        TaskEntry {
            tool_use_id: now.tool_use_id.or(before.tool_use_id),
            subagent_type: now.subagent_type.or(before.subagent_type),
            description: now.description.or(before.description),
            task_type: now.task_type.or(before.task_type),
            workflow_name: now.workflow_name.or(before.workflow_name),
            ..now
        }
    }

    /// The conversation of the subagent that `tool_use_id` started.
    fn subagent_msgs_of(&mut self, tool_use_id: &str) -> &mut Vec<Value> {
        self.read_back_msgs(tool_use_id);
        self.subagent_msgs
            .entry(tool_use_id.to_owned())
            .or_default()
    }

    /// Reads a conversation that only the database has (`saved_msgs`) back,
    /// in front of what came since. Whether it is all here now.
    fn read_back_msgs(&mut self, tool_use_id: &str) -> bool {
        let Some(task_id) = self.saved_msgs.get(tool_use_id) else {
            return true;
        };
        let Some((cwd, id)) = &self.state_key else {
            return false;
        };
        let Some(saved) = session_tasks_db::session_task(cwd, id, task_id) else {
            return false;
        };
        self.saved_msgs.remove(tool_use_id);
        self.prepend_subagent_msgs(tool_use_id.to_owned(), saved.inner_messages);
        true
    }

    fn prepend_subagent_msgs(&mut self, tool_use_id: String, mut earlier: Vec<Value>) {
        let list = self.subagent_msgs_of(&tool_use_id);
        earlier.append(list);
        let over = earlier.len().saturating_sub(MAX_INNER_MESSAGES);
        earlier.drain(..over);
        *list = earlier;
    }

    fn task_now(&self) -> i64 {
        self.task_clock.map_or_else(now_ms, |clock| clock())
    }

    fn has_live_background_agents(&self, now: i64) -> bool {
        // A dead CLI took its agents with it.
        !self.done
            && crate::background_agent_keepalive::has_live_background_agent(
                self.task_meta.values(),
                self.last_task_event_at,
                now,
            )
    }

    /// `persistTask`: write the task with its subagent's conversation
    /// (best effort). `throttle` skips it inside the window since the last
    /// write; any write restarts the window.
    ///
    /// A subagent that is done stays in the database only: a long chat has
    /// thousands.
    fn persist_task(&mut self, task_id: &str, throttle: bool) {
        let now = self.task_now();
        if throttle {
            let last = self
                .task_persist_throttle_at
                .get(task_id)
                .copied()
                .unwrap_or(0);
            if now - last < TASK_PERSIST_THROTTLE_MS {
                return;
            }
        }
        self.task_persist_throttle_at
            .insert(task_id.to_owned(), now);
        let meta = self.task_meta.get(task_id);
        let tool = meta.and_then(|m| m.tool_use_id.clone());
        // The whole row is written.
        if tool.as_ref().is_some_and(|t| !self.read_back_msgs(t)) {
            return;
        }
        let (Some(meta), Some((cwd, id))) = (self.task_meta.get(task_id), &self.state_key) else {
            return;
        };
        let messages = tool.as_ref().and_then(|t| self.subagent_msgs.get(t));
        let messages = messages.map_or(&[][..], Vec::as_slice);
        let saved = session_tasks_db::save_session_task(cwd, id, meta, messages).is_ok();
        if saved
            && !task_is_live(meta)
            && let Some(tool) = tool
            && self.subagent_msgs.remove(&tool).is_some()
        {
            self.saved_msgs.insert(tool, task_id.to_owned());
        }
    }

    /// `persistTaskForToolUse`: the throttled write for the first task
    /// whose parent `tool_use_id` this is (none yet: nothing to write).
    /// `trackScheduledLoops(message, at)`: `at` is the message's time (the
    /// transcript's on a replay), else now. Runs the tracker's database
    /// writes best effort, as TS fires them.
    ///
    /// `elsewhere`: from the transcript of a running chat, so a terminal's
    /// that has it open too. Those loops run there: they never arm, replace
    /// or cancel ours (GF1035). The TS takes them for its own.
    fn track_scheduled_loops(&mut self, message: &Value, at: Option<i64>, elsewhere: bool) {
        use crate::loop_ticks_db::{LoopTick, attach_loop_tick_tokens, record_loop_tick};
        use crate::session_loops::LoopEffect;
        let tracker = if elsewhere {
            &mut self.loops_elsewhere
        } else {
            &mut self.loops
        };
        let effects = tracker.track(message, at.unwrap_or_else(now_ms));
        let Some((cwd, id)) = &self.state_key else {
            return;
        };
        for effect in effects {
            match effect {
                LoopEffect::RecordTick {
                    tool_use_id,
                    prompt,
                    fired_at,
                    noop,
                } => record_loop_tick(
                    cwd,
                    &LoopTick {
                        session_id: id.clone(),
                        session_title: self.title.clone(),
                        tool_use_id,
                        prompt,
                        fired_at: fired_at as f64,
                        noop,
                    },
                ),
                LoopEffect::AttachTokens {
                    tool_use_id,
                    tokens,
                } => attach_loop_tick_tokens(cwd, &tool_use_id, tokens),
            }
        }
    }

    /// A wake-up lived in the process that armed it (a cron is armed again
    /// from the transcript). The TS goes on counting down to one that never
    /// comes; here the chat says that the loop doesn't go on (GF691).
    fn end_replayed_wakeups(&mut self) {
        let now = now_ms();
        let Some(l) = self.loops.pending_wakeup(now) else {
            return;
        };
        let count = self.loops.cancel_wakeups_up_to(now);
        self.broadcast(json!({"type": "loop_wakeups_cancelled", "at": now, "count": count}));
        // The CLI's own marks for a loop without a prompt say nothing to the
        // user.
        let prompt = match js::trim(&l.prompt) {
            p if p.is_empty() || p.starts_with("<<") => "/loop",
            p => p,
        };
        self.broadcast(json!({"type": "sdk", "message": {
            "type": "system",
            "subtype": "informational",
            "level": "warning",
            "content": format!("Claude was started again for this chat, so its loop doesn't continue here. To start it again, send: {prompt}"),
            "uuid": format!("loop-stopped-{}", l.tool_use_id),
            "session_id": self.state_key.as_ref().map(|(_, id)| id.clone()),
        }, "at": now}));
    }

    fn persist_task_for_tool_use(&mut self, tool_use_id: &str) {
        let task_id = self
            .task_meta
            .values()
            .find(|m| m.tool_use_id.as_deref() == Some(tool_use_id))
            .map(|m| m.task_id.clone());
        if let Some(task_id) = task_id {
            self.persist_task(&task_id, true);
        }
    }

    fn queue_reminder(&mut self, body: &str) {
        self.reminders.push(body);
    }

    fn take_reminders(&mut self) -> String {
        self.reminders.take().unwrap_or_default()
    }

    fn take_goal_reminder(&mut self) -> String {
        let Some(goal) = self.goal.goal.as_ref().filter(|_| !self.goal_announced) else {
            return String::new();
        };
        let goal = crate::reminders::as_content(goal);
        let out = format!(
            "<session-goal>\nThe user has set this goal for the session: {goal}\n\n\
             Work toward it. When you are confident it is fully accomplished, call the \
             mcp__claudius_goal__report_goal_achieved tool with a one-sentence summary. \
             If the goal sets its own limit (for example \"or stop after 20 turns\") and \
             only that limit ends it before the objective is met, call the tool with \
             outcome \"limit_reached\" instead. Otherwise, do not call it for partial progress.\n\
             </session-goal>\n\n"
        );
        self.goal_announced = true;
        out
    }

    fn pending_prompt_events(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for (id, p) in &self.pending_asks {
            out.push(prompt_events::ask_event(
                id,
                p.tool_use_id.as_ref(),
                &p.questions,
            ));
        }
        for p in self.pending_permissions.values() {
            out.push(p.meta.clone());
        }
        for p in self.pending_elicitations.values() {
            out.push(p.meta.clone());
        }
        for (id, p) in &self.pending_plans {
            let raw = Some(&p.raw).filter(|r| js::truthy(r));
            out.push(prompt_events::plan_event(
                id,
                p.tool_use_id.as_ref(),
                &p.plan,
                raw,
                p.agent_id.as_ref(),
            ));
        }
        out
    }

    fn announce_holder(&mut self) {
        let ev = json!({"type": "holder_changed", "holderId": self.holder_id});
        self.fan_out(&Arc::new(ev));
    }

    /// An internal error in this chat: it ends as one whose CLI is gone, and
    /// its next message starts it again. Nothing on a chat that has ended.
    fn crash(&mut self) {
        if std::mem::replace(&mut self.done, true) {
            return;
        }
        self.crashed = true;
        self.broadcast(json!({"type": "error", "message": CRASHED, "sessionEnded": true}));
        self.drain_pending_decisions("Aborted");
        self.turn_in_flight = false;
        self.broadcast_turn_status_if_changed();
    }

    /// The time of the oldest message in the buffer.
    fn oldest_message_at(&self) -> Option<i64> {
        let of = |e: &Value| e["at"].as_i64().filter(|_| ev_type(e) == "sdk");
        self.buffer.iter().find_map(|e| of(e))
    }

    /// `drainPendingDecisions(reason)`.
    fn drain_pending_decisions(&mut self, reason: &str) {
        for (id, p) in std::mem::take(&mut self.pending_permissions) {
            self.bus.mark_read(&id);
            let _ = p.tx.send(PermissionResult::deny(reason));
            self.prompt_settled("permission", &id);
        }
        for (id, p) in std::mem::take(&mut self.pending_asks) {
            self.bus.mark_read(&id);
            let _ = p.tx.send(PermissionResult::deny(reason));
            self.prompt_settled("ask", &id);
        }
        for (id, p) in std::mem::take(&mut self.pending_elicitations) {
            self.bus.mark_read(&id);
            let _ = p.tx.send(json!({"action": "cancel"}));
            self.prompt_settled("elicitation", &id);
        }
        for (id, p) in std::mem::take(&mut self.pending_plans) {
            self.bus.mark_read(&id);
            let _ = p.tx.send(PermissionResult::deny(reason));
            self.prompt_settled("plan", &id);
        }
    }
}

/// `TODOS_AUTO_CLEAR_MS`: a replayed list untouched this long is dropped at
/// start.
const TODOS_AUTO_CLEAR_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

/// Not in the TS, which has no such state.
const CRASHED: &str = "Claudius hit an internal error in this chat. Send a message to continue.";

/// Why `clear_todos` ran (`todos_auto_cleared.reason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodosClearReason {
    /// The user's Clear: no toast.
    Manual,
    /// Untouched too long.
    Stale,
    /// Every item done.
    Completed,
}

impl TodosClearReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Stale => "stale",
            Self::Completed => "completed",
        }
    }
}

/// A user's per-item edit (`POST /:id/todos/:itemId` `action`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoItemAction {
    Complete,
    Reopen,
    InProgress,
    Delete,
}

impl TodoItemAction {
    /// The wire `action` → the edit, or `None` for anything else.
    pub fn parse(action: &str) -> Option<Self> {
        Some(match action {
            "complete" => Self::Complete,
            "reopen" => Self::Reopen,
            "in_progress" => Self::InProgress,
            "delete" => Self::Delete,
            _ => return None,
        })
    }

    /// The status the override records.
    fn override_status(self) -> &'static str {
        match self {
            Self::Complete => "completed",
            Self::Reopen => "pending",
            Self::InProgress => "in_progress",
            Self::Delete => "deleted",
        }
    }
}

/// What a persisted `manualTodoOverrides` value may be.
fn override_status_from(v: &Value) -> Option<&'static str> {
    match v.as_str()? {
        "completed" => Some("completed"),
        "pending" => Some("pending"),
        "in_progress" => Some("in_progress"),
        "deleted" => Some("deleted"),
        _ => None,
    }
}

/// A tool result's text: a string `content`, or the concatenated truthy
/// `text` of its `{type: "text"}` parts (`+=`, so a non-string prints as
/// `String(v)`).
fn tool_result_text(raw: &Value) -> String {
    match raw.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter(|c| c.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|c| c.get("text").filter(|t| js::truthy(t)))
            .map(|t| js::to_string(Some(t)))
            .collect(),
        _ => String::new(),
    }
}

/// `entry.id === id` for a to-do entry (only objects carry an id; TS
/// throws on a `null` entry).
fn todo_has_id(entry: &Value, id: &str) -> bool {
    entry.get("id").and_then(Value::as_str) == Some(id)
}

pub use crate::reminders::wrap_reminder;

pub fn midturn_inject_reminder_body() -> &'static str {
    "The user sent the message that follows while you were still working on the previous turn. After completing your current task, you MUST address that message. Do not ignore it. This is an automated reminder — the user has NOT acknowledged that the prior task is done."
}
pub fn auto_mode_exit_reminder_body() -> &'static str {
    "## Exited Auto Mode\nYou have exited auto mode. The user may now want to interact more directly. You should ask clarifying questions when the approach is ambiguous rather than making assumptions."
}
pub fn verify_plan_reminder_body() -> &'static str {
    "You have completed implementing the plan. Verify that all plan items were completed correctly by checking the work directly in this session, NOT via the Task tool or a subagent — the parent context already holds the plan's state, tool history, and edited files that a fresh sub-agent would lose."
}

/// `isTransportClosedError(message)`: the SDK's own "can't reach the
/// engine" rejections (`/query closed before response|transport is not
/// ready|transport closed|process exited|aborted/i`), as opposed to the
/// engine answering a control request with an error (a refusal). The `i`
/// flag without `u` folds ASCII letters only.
pub fn is_transport_closed_error(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    [
        "query closed before response",
        "transport is not ready",
        "transport closed",
        "process exited",
        "aborted",
    ]
    .iter()
    .any(|p| m.contains(p))
}

pub fn plan_mode_reentry_reminder_body(prior: &str) -> String {
    format!(
        "## Re-entering Plan Mode\nYou are returning to plan mode after having previously exited it. A plan from your previous planning session is reproduced below — treat this as a fresh planning round rather than assuming the prior plan still applies.\n\nPrevious plan:\n{prior}"
    )
}
/// `ultrathinkReminderBody(text, inlinePastes)`. CC 2.1.311 — the keyword
/// only counts where the engine's quote- and path-aware finder sees it
/// ([`crate::ultrathink_keyword`]): not inside backticks, quotes or
/// brackets, not as part of a file path or flag, and not inside a large
/// paste.
pub fn ultrathink_reminder_body(text: &str, inline_pastes: &[String]) -> Option<&'static str> {
    crate::ultrathink_keyword::has_ultrathink_keyword(text, inline_pastes).then_some(
        "The user included the keyword \"ultrathink\", requesting deeper reasoning on this turn. Reason as thoroughly as the task warrants.",
    )
}
fn local_date_key() -> String {
    crate::reminders::local_date_key(chrono::Local::now().date_naive())
}

// JS `.` stops at every line terminator, not just `\n`.
static WORKTREE_ROOT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([^\n\r\u{2028}\u{2029}]*/\.claude/worktrees/[^/]+)(?:/|$)").unwrap()
});
/// `worktreeRootFromPath`.
pub fn worktree_root_from_path(p: &str) -> Option<String> {
    WORKTREE_ROOT.captures(p).map(|c| c[1].to_owned())
}

/// `buildQueryEnv`.
pub fn build_query_env(
    env_override: Option<&HashMap<String, String>>,
    restricted: bool,
) -> HashMap<String, String> {
    let mut env: HashMap<String, String> = env_override
        .cloned()
        .unwrap_or_else(claudius_agent::process_env);
    // CC 2.1.331: drop the desktop host's ELECTRON_RUN_AS_NODE (see host_env.rs).
    crate::host_env::scrub_host_env_in_place(&mut env);
    env.insert("CLAUDE_CODE_ENABLE_TODO_TOOLS".into(), "1".into());
    env.insert("CLAUDE_CODE_STARTUP_FAILURE_RESULTS".into(), "1".into());
    if restricted {
        env.insert("CLAUDE_CODE_RESTRICTED".into(), "1".into());
    }
    env
}

/// `readLimits(cwd).limits` → `(maxWebSearches, maxSubagents)`: the file
/// read as `readFile(…, "utf8")` + `JSON.parse` read it (S27b).
fn read_tool_budget_limits(cwd: &str) -> [Option<f64>; 2] {
    let home = paths::home_dir().to_string_lossy().into_owned();
    let cwd = &crate::limits_store::caps_folder(&home, cwd);
    let file = paths::claudius_root()
        .join("limits")
        .join(format!("{}.json", paths::encode_project_dir(cwd)));
    let v: Value = std::fs::read(file)
        .ok()
        .and_then(|b| js::json_parse(&String::from_utf8_lossy(&b)).ok())
        .unwrap_or(Value::Null);
    let l = v.get("limits");
    let g = |k: &str| crate::caps::stored(l.and_then(|l| l.get(k))).unwrap_or_default();
    [g("maxWebSearches"), g("maxSubagents")]
}

pub struct Session {
    pub id: String,
    pub cwd: String,
    pub created_at: i64,
    opts: SessionOptions,
    weak: Weak<Session>,
    st: Mutex<State>,
    query: Mutex<Option<QueryHandle>>,
    input_tx: mpsc::UnboundedSender<ToCli>,
    input_rx: Mutex<Option<mpsc::UnboundedReceiver<ToCli>>>,
    abort: CancellationToken,
    sub_count: watch::Sender<usize>,
    /// Held over each step that the TS runs without serving another request:
    /// the check and the send or insert of a new message, a drain's pop and
    /// send, a queue change and its re-read. So the chat, the queue and the
    /// CLI see the messages in one order.
    ///
    /// Taken before the manager's lock and `st`, never while holding either
    /// or inside a database closure, and never held across an `.await`.
    /// [`Self::mark_ended`] doesn't take it: a session can end between a pop
    /// and its send ([`Self::put_back_queued`]).
    order: Mutex<()>,
    tool_budget_limits: Mutex<[Option<f64>; 2]>,
    /// Which clear ([`State::todo_clears`]) wrote `todosClearedAt` last, held
    /// over each write of it.
    todos_clear_saved: Mutex<u64>,
    /// `jsonlWatcher` + `jsonlResyncTimer`: see [`Session::start_jsonl_watcher`].
    jsonl_watcher: Mutex<WatchSlot>,
    /// Watch starts still running on their thread (whether or not their
    /// watch will be installed): see [`Session::wait_jsonl_watcher`].
    jsonl_watch_pending: AtomicUsize,
    /// `jsonlResyncBusy`: set while [`Session::resync_from_disk`] runs, so a
    /// watch event that lands meanwhile re-arms instead of stacking work.
    jsonl_resync_busy: AtomicBool,
    /// `fullUsageMemo`: see [`Session::get_usage_behaviors`].
    full_usage: crate::usage_behaviors::FullUsageMemo<claudius_agent::QueryId>,
    /// The MCP needs-auth / disconnected notices ([`crate::mcp_notices`]).
    pub mcp_notices: crate::mcp_notices::McpNotices,
    /// The manager that created this session, for `recoverInPlace` and
    /// `noteThinkingRecoverySuccess`; the process-wide one otherwise.
    manager: std::sync::OnceLock<Weak<crate::session_manager::SessionManager>>,
    /// `permissionModeChain` (CC 2.1.314): the last switch's "settled"
    /// signal (its sender drops when it is over), which the next one waits
    /// for. See [`Session::try_set_permission_mode`].
    permission_mode_chain: Mutex<Option<oneshot::Receiver<()>>>,
    /// U23a: the process that took this session over, once it has.
    lost_claim_to: Mutex<Option<crate::session_locks::SessionOwner>>,
}

/// `SetPermissionModeResult` (CC 2.1.314 / SDK 0.3.332): what a switch reports
/// — the mode in use once it settled (coercions included), any refusal, and
/// any engine substitution. `POST /api/sessions/:id/mode` answers with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetPermissionModeResult {
    pub mode: String,
    pub refused: Option<PermissionModeRefusal>,
    pub substituted: Option<PermissionModeSubstitution>,
}

/// `PermissionModeRefusal`: the mode the engine refused (after the
/// restricted / auto coercions) and the error its control response carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionModeRefusal {
    pub requested: String,
    pub reason: String,
}

/// SDK 0.3.332: the engine took the switch but landed in another mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionModeSubstitution {
    pub requested: String,
}

/// CC 2.1.327: cut-history notice for a resumed session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResumeGap {
    pub uuid: String,
    pub content: String,
}

/// Result of [`Session::interrupt_with`] (CC 2.1.346).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InterruptResult {
    pub still_queued: Vec<String>,
    pub cancelled_loop_wakeups: u64,
}

/// What `setModel` resolves to on success: `{ok: true, model}`, plus
/// `{unrecognizedModelWarning, unrecognizedModelWarningId}` when the switch
/// warned (CC 2.1.316). `model` is the value it got, as it came (`Null`:
/// `undefined`, a reset).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSwitched {
    pub model: Value,
    pub warning: Option<UnrecognizedModelWarning>,
}

/// CC 2.1.316's unknown-model warning ([`model_recognition`]) and the id
/// minted for it (`randomUUID()`), the same on the `model_changed`
/// broadcast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnrecognizedModelWarning {
    pub text: String,
    pub id: String,
}

/// Why `setModel` didn't switch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetModelError {
    /// `{ok: false, error, model}`: the engine refused the switch; `model`
    /// is the one still in use (`this.model` as it is, `Null` for none).
    /// The route answers 409.
    Refused { error: String, model: Value },
    /// A throw out of `setModel` (after the engine took the switch, before
    /// the broadcast); the route answers Next's empty 500.
    Thrown(String),
}

impl SetPermissionModeResult {
    /// The TS object: `{mode}`, or `{mode, refused: {requested, reason}}`.
    pub fn to_json(&self) -> Value {
        let mut out = json!({"mode": self.mode});
        if let Some(r) = &self.refused {
            out["refused"] = json!({"requested": r.requested, "reason": r.reason});
        }
        if let Some(s) = &self.substituted {
            out["substituted"] = json!({"requested": s.requested});
        }
        out
    }
}

/// The JSONL watcher's state ([`Session::start_jsonl_watcher`]).
enum WatchSlot {
    Idle,
    /// The watch is being set up on a blocking thread.
    Starting,
    /// Held for its `Drop`, which stops the watch.
    Running {
        _watch: JsonlWatch,
    },
}

/// What the input pump writes to the CLI, in the order it was sent.
enum ToCli {
    Message(Value),
    /// A Stop: it must not reach the CLI before a message sent before it,
    /// which would then run (GF918).
    Interrupt(
        claudius_agent::InterruptOptions,
        oneshot::Sender<Result<claudius_agent::SentInterrupt, claudius_agent::AgentError>>,
    ),
}

/// A live SSE subscription. Dropping it unsubscribes (and releases the
/// holder slot if this tab held it).
pub struct Subscription {
    session: Arc<Session>,
    id: u64,
    tab_id: Option<String>,
    rx: mpsc::UnboundedReceiver<Arc<Value>>,
}

impl Subscription {
    /// The next event, shared with the chat and its other tabs.
    pub async fn recv_shared(&mut self) -> Option<Arc<Value>> {
        self.rx.recv().await
    }

    /// The next event, to change or keep.
    pub async fn recv(&mut self) -> Option<Value> {
        self.recv_shared().await.map(Arc::unwrap_or_clone)
    }

    /// The next event, if one is there already.
    pub fn try_recv(&mut self) -> Result<Value, mpsc::error::TryRecvError> {
        self.rx.try_recv().map(Arc::unwrap_or_clone)
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let count = {
            // Ending the chat while this thread unwinds could panic again,
            // which would end the process. The next caller does it.
            let mut st = if std::thread::panicking() {
                let st = self.session.st.lock();
                st.unwrap_or_else(PoisonError::into_inner)
            } else {
                self.session.state()
            };
            st.subs.retain(|s| s.id != self.id);
            if self.tab_id.is_some() && self.tab_id == st.holder_id {
                st.holder_id = None;
                st.announce_holder();
            }
            st.subs.len()
        };
        self.session.sub_count.send_replace(count);
    }
}

/// A chat's state, held to end it: see [`Session::try_ending`].
pub(crate) struct Ending<'a> {
    session: &'a Session,
    st: MutexGuard<'a, State>,
}

impl Ending<'_> {
    /// [`Session::mark_ended`].
    pub(crate) fn mark(mut self, when: EndIf) -> bool {
        let (st, abort) = (&mut *self.st, &self.session.abort);
        let go = match when {
            EndIf::Always => true,
            EndIf::Unwatched => st.subs.is_empty() && !st.has_pending_user_prompts(),
            EndIf::Idle => {
                st.status() == TurnStatus::Idle && !st.has_live_background_agents(st.task_now())
            }
        };
        if !go {
            return false;
        }
        // A death that predates this call is remembered, because the
        // abort below would otherwise make `is_dead()` read false for a
        // session `restart_if_dead` replaced and then had to put back
        // (CC 2.1.311).
        if st.done && !abort.is_cancelled() {
            st.died_on_its_own = true;
        }
        abort.cancel();
        st.done = true;
        true
    }
}

/// When [`Session::mark_ended`] still goes ahead, decided in the same step.
#[derive(Clone, Copy, Debug)]
pub(crate) enum EndIf {
    Always,
    /// The idle cleanup's: no tab is attached and no prompt is waiting.
    Unwatched,
    /// A delete's or a move's: not mid-turn, not waiting on a prompt.
    Idle,
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum SessionError {
    #[error("invalid session id")]
    InvalidId,
}

impl Session {
    pub fn new(opts: SessionOptions) -> Result<Arc<Session>, SessionError> {
        let id = opts
            .id
            .clone()
            .or_else(|| opts.resume.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        if !crate::is_safe_id(&id) {
            return Err(SessionError::InvalidId);
        }
        let cwd = opts.cwd.clone().unwrap_or_else(|| {
            std::env::current_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "/".into())
        });
        let restricted = opts.restricted_mode == Some(true);
        let mut mode = opts
            .permission_mode
            .clone()
            .unwrap_or_else(|| "default".into());
        if restricted && mode == "bypassPermissions" {
            mode = "default".into();
        }
        let (input_tx, input_rx) = mpsc::unbounded_channel();
        let (sub_count, _) = watch::channel(0usize);
        let state = State {
            model: opts.model.clone(),
            model_raw: opts.odd.model.clone(),
            agent: opts.agent.clone(),
            permission_mode: mode,
            planning: false,
            tips: events::DEFAULT_TIPS.clone(),
            latest_user_prompt_at: f64::NEG_INFINITY,
            latest_todos_at: f64::NEG_INFINITY,
            state_key: Some((cwd.clone(), id.clone())),
            ephemeral: opts.persist_session == Some(false),
            bus: crate::session_notify::BusFeed::new(&cwd, &id),
            ..Default::default()
        };
        Ok(Arc::new_cyclic(|weak| Session {
            id,
            cwd,
            created_at: now_ms(),
            opts,
            weak: weak.clone(),
            st: Mutex::new(state),
            query: Mutex::new(None),
            input_tx,
            input_rx: Mutex::new(Some(input_rx)),
            abort: CancellationToken::new(),
            sub_count,
            order: Mutex::new(()),
            todos_clear_saved: Mutex::default(),
            tool_budget_limits: Mutex::new([None, None]),
            jsonl_watcher: Mutex::new(WatchSlot::Idle),
            jsonl_watch_pending: AtomicUsize::new(0),
            jsonl_resync_busy: AtomicBool::new(false),
            full_usage: crate::usage_behaviors::FullUsageMemo::new(now_ms),
            mcp_notices: Default::default(),
            manager: std::sync::OnceLock::new(),
            lost_claim_to: Mutex::new(None),
            permission_mode_chain: Mutex::new(None),
        }))
    }

    fn arc(&self) -> Arc<Session> {
        self.weak.upgrade().expect("session alive")
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.state())
    }

    /// The chat's state. After a panic under this lock its parts may not
    /// agree with each other, so the chat ends here; its next message starts
    /// it again from the transcript (GF871).
    fn state(&self) -> MutexGuard<'_, State> {
        crate::blocking::lock(&self.st).unwrap_or_else(|e| self.crashed(e))
    }

    fn crashed<'a>(&self, e: PoisonError<MutexGuard<'a, State>>) -> MutexGuard<'a, State> {
        self.st.clear_poison();
        let mut st = e.into_inner();
        tracing::error!(target: log::SESSION, "[session] {} ended after a panic", self.id);
        st.crash();
        self.close_cli_soon();
        st
    }

    /// The chat's state to end it, without waiting: `None` while something
    /// else has it. What the manager uses under its own lock, which must not
    /// wait for one chat (GF891).
    pub(crate) fn try_ending(&self) -> Option<Ending<'_>> {
        let st = match self.st.try_lock() {
            Ok(st) => st,
            Err(TryLockError::Poisoned(e)) => self.crashed(e),
            Err(TryLockError::WouldBlock) => return None,
        };
        Some(Ending { session: self, st })
    }

    /// Wait until [`Self::try_ending`] may get it.
    pub(crate) fn wait_ending(&self) {
        drop(self.state());
    }

    /// End the CLI, but not through `abort`: [`Self::is_dead`] stays true, so
    /// the chat can be started again. On a task of its own, as the caller may
    /// hold the state's lock.
    fn close_cli_soon(&self) {
        let rt = tokio::runtime::Handle::try_current();
        if let (Some(me), Ok(rt)) = (self.weak.upgrade(), rt) {
            rt.spawn(async move {
                if let Some(h) = me.handle() {
                    h.close().await;
                }
            });
        }
    }

    /// See [`Session::order`]'s field. It guards no data, so a panic under it
    /// leaves nothing to distrust.
    fn ordered(&self) -> Ordered<'_> {
        crate::blocking::lock(&self.order).unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn handle(&self) -> Option<QueryHandle> {
        self.query
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn cli_pid(&self) -> Option<u32> {
        self.handle()?.pid()
    }

    pub fn broadcast(&self, ev: Value) {
        let model_changed = ev_type(&ev) == "model_changed";
        let live_init = self.before_live_init(&ev);
        // CC 2.1.300 — a live credits-rejected notice turns fast mode off.
        let fast_off =
            crate::fast_mode::is_credits_rejected_event(&ev) && !self.with(|st| st.is_replaying);
        self.with(|st| st.broadcast(ev));
        if fast_off {
            self.spawn_fast_off();
        }
        // A model switch (picker, `/model`, auto-fallback, resume) can change
        // the applied effort: each model has its own default and levels.
        if model_changed {
            self.refresh_applied_effort();
        }
        if let Some(model) = live_init {
            self.after_live_init(model);
        }
    }

    // ───────────────────────────── accessors ─────────────────────────────

    pub fn model(&self) -> Option<String> {
        self.with(|st| st.model.clone())
    }
    /// `session.agent`: the main-thread agent, `None` for the default one.
    pub fn agent(&self) -> Option<String> {
        self.with(|st| st.agent.clone())
    }
    pub fn effective_model(&self) -> Option<String> {
        self.with(|st| st.effective_model())
    }
    pub fn title(&self) -> Option<String> {
        self.with(|st| st.title.clone())
    }
    /// `pendingTitleMirror`: a rename still waiting for a transcript to
    /// append it to (CC 2.1.309). Read by the tests.
    pub fn pending_title_mirror(&self) -> Option<String> {
        self.with(|st| st.pending_title_mirror.clone())
    }
    /// The cached advisor (`GET /advisor` falls back to settings.json on `None`).
    /// None once the advisor has turned off: nothing is shown, cleared or
    /// announced for it any more.
    pub fn advisor_model(&self) -> Option<String> {
        self.with(|st| {
            crate::advisor::offered(st.advisor_off_at)
                .then(|| st.advisor_model.clone())
                .flatten()
        })
    }
    /// When the advisor turns off for this session (`None`: it stays).
    pub fn advisor_off_at(&self) -> Option<i64> {
        self.with(|st| st.advisor_off_at)
    }
    /// The mode in use, and whether the user picked it here.
    pub(crate) fn picked_mode(&self) -> (String, bool) {
        self.with(|st| (st.permission_mode.clone(), st.permission_mode_picked))
    }

    pub fn permission_mode(&self) -> String {
        self.with(|st| st.permission_mode.clone())
    }
    pub fn status(&self) -> TurnStatus {
        self.with(|st| st.status())
    }
    pub fn is_done(&self) -> bool {
        self.with(|st| st.done)
    }
    /// Whether a restart would stop something: a turn, an open question, an
    /// agent, a background command or a `!` command.
    pub fn is_at_work(&self) -> bool {
        self.with(|st| {
            !st.done && (st.status() != TurnStatus::Idle || st.has_active_background_work())
        }) || crate::bash_mode::bash_is_running(&self.id)
    }
    pub fn has_pending_user_prompts(&self) -> bool {
        self.with(|st| st.has_pending_user_prompts())
    }

    /// CC 2.1.347 — `isIdleForDispatch()`: true when a new message can go
    /// straight to the SDK (no turn or foreground subagent running and no
    /// blocking prompt open; a docked `nonBlocking` ask does not block).
    pub fn is_idle_for_dispatch(&self) -> bool {
        self.with(|st| st.is_idle_for_dispatch())
    }

    /// Queue a next-turn `<system-reminder>` on this session instance.
    pub fn queue_reminder(&self, body: &str) {
        self.with(|st| st.queue_reminder(body));
    }

    /// CC 2.1.330 — per-transcript `uuid → ForkedFrom` cache. Read once per
    /// transcript id before replaying, so broadcasts run without yielding.
    /// `file` is the transcript the caller read.
    fn read_fork_lineage(
        &self,
        id: &str,
        file: &std::path::Path,
    ) -> Arc<HashMap<String, crate::fork_lineage::ForkedFrom>> {
        if let Some(cached) = self.with(|st| st.fork_lineage.get(id).cloned()) {
            return cached;
        }
        let map =
            crate::transcript_cache::facts(file).map_or_else(Arc::default, |f| f.forked.clone());
        self.with(|st| {
            st.fork_lineage.insert(id.to_owned(), map.clone());
        });
        map
    }
    pub fn subscriber_count(&self) -> usize {
        self.with(|st| st.subs.len())
    }
    pub fn subscriber_count_watch(&self) -> watch::Receiver<usize> {
        self.sub_count.subscribe()
    }
    pub fn buffer_snapshot(&self) -> Vec<Value> {
        self.with(|st| st.buffer.iter().map(|ev| Value::clone(ev)).collect())
    }
    pub fn recent_denials(&self) -> Vec<Value> {
        self.with(|st| st.recent_denials.clone())
    }
    /// Wait until the notification-bus calls made so far have run
    /// ([`crate::session_notify`]).
    pub async fn notifications_settled(&self) {
        let feed = self.with(|st| st.bus.clone());
        feed.settled().await;
    }
    /// `injectDenialForTesting` (the dev-only `dev-inject-denial` route): seed
    /// the denial ring without a real `permission_denied` event.
    pub fn inject_denial_for_testing(&self, tool_name: &str, reason_type: &str) {
        self.with(|st| {
            st.push_denial(
                json!({"toolName": tool_name, "reasonType": reason_type, "at": now_ms()}),
            )
        });
    }
    pub fn options(&self) -> &SessionOptions {
        &self.opts
    }
    /// Why there is no [`Self::query_handle`]: the launch error, as every
    /// request on TS's query then rejects, or that none was started.
    pub fn no_query_error(&self) -> String {
        self.with(|st| st.launch_error.clone())
            .unwrap_or_else(|| "session not active".to_owned())
    }

    /// The live query, if the CLI was launched.
    pub fn query_handle(&self) -> Option<QueryHandle> {
        self.handle()
    }

    // ── Account pin (crate::account_drift, crate::account_pinning) ──

    /// The account this session runs under, and its drift from the active one.
    pub fn account_pin(&self) -> crate::account_drift::AccountPin {
        self.with(|st| st.account_pin.clone())
    }

    /// Replace the session's account fields (start sets them).
    pub fn set_account_pin(&self, pin: crate::account_drift::AccountPin) {
        self.with(|st| st.account_pin = pin);
    }

    /// `refreshAccountDrift`: re-check the drift against `store`'s active
    /// profile (a store that fails to read counts as none) and tell every
    /// tab when it changed (`account_changed`). A session without a pin
    /// reads nothing.
    pub fn refresh_account_drift(&self, store: &crate::accounts::AccountsStore) {
        if !self.with(|st| st.account_pin.is_set()) {
            return;
        }
        let active = store.get_active_profile().ok().flatten();
        self.with(|st| {
            if let Some(ev) = st.account_pin.refresh(active.as_ref()) {
                st.broadcast(ev);
            }
        });
    }

    /// `noteAccountAutoRotateObservation` for a rate-limit wall: once per
    /// session, rotate the active profile when the user turned auto-rotate
    /// on ([`crate::account_pinning::auto_rotate`]) and tell every tab. The
    /// live query keeps its credential; the next session spawns on the new
    /// profile.
    fn note_account_auto_rotate_observation(&self) {
        if self.with(|st| st.account_auto_rotated) {
            return;
        }
        let store = crate::accounts::AccountsStore::from_env();
        if let Some(ev) = crate::account_pinning::auto_rotate(&store) {
            self.with(|st| {
                st.account_auto_rotated = true;
                st.broadcast(ev);
            });
        }
    }

    /// Set by [`SessionManager::create`](crate::session_manager::SessionManager::create).
    pub(crate) fn attach_manager(&self, manager: Weak<crate::session_manager::SessionManager>) {
        let _ = self.manager.set(manager);
    }

    fn manager(&self) -> Arc<crate::session_manager::SessionManager> {
        self.manager
            .get()
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| crate::session_manager::session_manager().clone())
    }

    /// `getRebuildOpts()`: every create option, with the live model, agent
    /// and permission mode, so a rebuild under the same id
    /// (`recover_in_place`, `restart_in_place`) changes nothing else. The
    /// caller adds `resume` / `resume_session_at`.
    pub fn rebuild_options(&self) -> SessionOptions {
        let (model, agent, permission_mode) = self.with(|st| {
            (
                st.model.clone(),
                st.agent.clone(),
                match st.planning {
                    true => "plan".to_owned(),
                    false => st.permission_mode.clone(),
                },
            )
        });
        SessionOptions {
            id: None,
            cwd: Some(self.cwd.clone()),
            model,
            agent,
            permission_mode: Some(permission_mode),
            resume: None,
            resume_session_at: None,
            ..self.opts.clone()
        }
    }

    /// `resumeSessionAt` as TS reads it (`this.resumeAt ? … : …`): an empty
    /// one is unset, so it neither slices the replay nor reaches the CLI.
    fn resume_at(&self) -> Option<&str> {
        self.opts
            .resume_session_at
            .as_deref()
            .filter(|a| !a.is_empty())
    }

    // ─────────────────────────────── start ───────────────────────────────

    /// What the last `start()` threw, if it did (the JS error's `name` and
    /// `message`), taken once.
    pub fn take_start_error(&self) -> Option<(&'static str, String)> {
        self.with(|st| st.start_error.take())
    }

    /// `start()` — replay history (on resume), load per-session state, spawn
    /// the CLI and begin consuming its stream.
    pub async fn start(&self) {
        self.start_with(&mut None, &CancellationToken::new()).await;
    }

    /// The project whose settings and hooks this chat runs on, once its
    /// folder answers; else the message to end the start with.
    async fn ask_folders(&self) -> Result<Option<String>, String> {
        validate_workspace_cwd(&self.cwd).await?;
        // Off the async workers, as it can wait for folders and run git. A
        // worktree whose repository doesn't answer must not run on its own
        // settings and hooks, so that start ends like one whose own folder
        // doesn't answer.
        let cwd = self.cwd.clone();
        crate::off_workers(move || crate::trusted_cwd::project_config_root_for(&cwd))
            .await
            .map_err(|silent| unreadable_folder(&silent, &folder::silent_error()))
    }

    /// [`Self::start`], with what a rebuild sends first: it runs before the
    /// queue is drained, so its prompt goes ahead of the messages that wait.
    /// Left in place when the start ends early or its CLI can't launch.
    pub(crate) async fn start_with(
        &self,
        on_started: &mut Option<OnStarted>,
        cancel: &CancellationToken,
    ) {
        if self.handle().is_some() {
            return;
        }
        // Nothing is set up yet, so a start called off while a folder is
        // waited for (its chat deleted or moved, the host exiting) ends
        // here: its caller sees `cancel` too.
        let ready = tokio::select! {
            biased;
            () = cancel.cancelled() => return,
            ready = self.ask_folders() => ready,
        };
        let config_root = match ready {
            Ok(root) => root,
            Err(msg) => {
                // Ended, as after a failed launch: a message sent to it is
                // refused, not swallowed, and the next one looks again
                // (GF894).
                self.with(|st| {
                    st.launch_error = Some(msg.clone());
                    st.folder_failed = true;
                    st.done = true;
                    st.broadcast(json!({"type": "error", "message": msg}));
                });
                return;
            }
        };
        *self
            .tool_budget_limits
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = read_tool_budget_limits(&self.cwd);
        self.warn_if_limits_unreadable();
        // CC 2.1.331 — hide the permission card's "Always" buttons when managed
        // settings enforce `allowManagedPermissionRulesOnly`.
        let managed_rules_only =
            crate::managed_permission_policy::resolve_managed_rules_only(&self.cwd);
        self.with(|st| st.managed_rules_only = managed_rules_only);
        // `sweepOrphanedActionableForSession`: an earlier life's prompts are unanswerable.
        self.with(|st| st.bus.sweep());

        // Seed the to-do cutoff from the durable clear marker before the
        // replay, so pre-clear TodoWrite / TaskCreate entries bounce
        // instead of resurrecting a cleared list on every restart.
        let persisted = sessions_db::get_session_state(&self.cwd, &self.id);
        if let Some(cleared_at) = persisted
            .get("todosClearedAt")
            .and_then(Value::as_f64)
            .filter(|f| f.is_finite())
        {
            self.with(|st| st.latest_todos_at = cleared_at);
        }
        // The user's per-item edits, applied after the replay (which can't
        // drop them: replayed touches predate every surviving override).
        // Unknown statuses and empty ids are skipped.
        if let Some(Value::Object(raw)) = persisted.get("manualTodoOverrides") {
            let overrides: IndexMap<String, &'static str> = js::own_keys_order(raw)
                .into_iter()
                .filter(|(id, _)| !id.is_empty())
                .filter_map(|(id, v)| Some((id.clone(), override_status_from(v)?)))
                .collect();
            self.with(|st| st.manual_todo_overrides = overrides);
        }
        let bash_folder = persisted.get(BASH_FOLDER_KEY).and_then(Value::as_str);
        self.with(|st| st.bash_folder = bash_folder.map(str::to_owned));
        self.with(|st| st.is_replaying = true);
        // Off the async workers: a long chat takes a while to read.
        let me = self.arc();
        crate::off_workers(move || me.load_history()).await;
        // Not for a chat that was deleted or moved meanwhile.
        if !cancel.is_cancelled() && !self.abort.is_cancelled() {
            self.restore_bash_output(&persisted);
            self.with(State::end_replayed_wakeups);
        }
        self.with(|st| st.is_replaying = false);
        // Deleted, moved or ended meanwhile: nothing may be started or saved.
        if cancel.is_cancelled() || self.abort.is_cancelled() {
            return;
        }

        // The replay may have rebuilt a list: drop it if it's been
        // untouched for `TODOS_AUTO_CLEAR_MS` (an abandoned session), or if
        // every item is done (a session that finished and went idle).
        let stale = self.with(|st| {
            st.latest_todos.as_ref().is_some_and(|l| !l.is_empty())
                && st.latest_todos_at.is_finite()
                && now_ms() as f64 - st.latest_todos_at > TODOS_AUTO_CLEAR_MS
        });
        if stale {
            self.clear_todos(TodosClearReason::Stale);
        }
        // The user's edits paint over the replayed list (no broadcast: no
        // one is subscribed yet; `subscribe()`'s snapshot carries it).
        self.with(|st| st.apply_manual_todo_overrides());
        let all_done = self.with(|st| {
            st.latest_todos.as_ref().is_some_and(|l| {
                !l.is_empty()
                    && l.iter()
                        .all(|t| t.get("status").and_then(Value::as_str) == Some("completed"))
            })
        });
        if all_done {
            self.clear_todos(TodosClearReason::Completed);
        }

        let (model, title) = self.with(|st| (st.model.clone(), st.title.clone()));
        let _ =
            sessions_db::upsert_session(&self.id, &self.cwd, model.as_deref(), title.as_deref());
        let goal = sessions_db::get_session_goal(&self.cwd, &self.id);
        self.with(|st| {
            st.goal_announced = goal.goal.is_some();
            st.goal = goal;
        });

        // `readSettings(…).catch(() => ({}))`, then `userSettings.spinnerTipsEnabled`,
        // which throws on a `null` file: `start()` fails.
        let user_settings = settings::read_settings_js(Scope::User, &self.cwd);
        let Some(mut user_settings) = user_settings.unwrap_or_else(|_| Some(Map::new())) else {
            let msg = settings::null_property_error("spinnerTipsEnabled");
            self.with(|st| st.start_error = Some(("TypeError", msg)));
            return;
        };
        let cwd = self.cwd.clone();
        crate::off_workers(move || crate::output_styles::repair_saved(&cwd)).await;
        // The account this session runs under (its pin, else the active
        // profile) and the CLI's environment for it; a profile whose config
        // dir can't be provisioned fails the start (S30).
        let account = crate::account_pinning::start_account(
            &crate::accounts::AccountsStore::from_env(),
            &self.cwd,
            &self.id,
            self.opts.runtime.env_override.as_ref(),
        );
        match account {
            Ok(a) => self.with(|st| {
                st.account_pin = a.pin;
                st.active_profile_expires_at = a.expires_at;
                st.account_env = a.env;
            }),
            Err(e) => {
                self.with(|st| st.start_error = Some(("Error", e.0)));
                return;
            }
        }
        // `resolveUltrathinkDisabled` (CC 2.1.316): the query env, then each
        // settings scope's `env` block (user < project < local); a restricted
        // session's engine ignores the settings files.
        let query_env = self.query_env();
        let layers = if self.opts.restricted_mode == Some(true) {
            Vec::new()
        } else {
            let scope = |s| settings::read_settings_value(s, &self.cwd).unwrap_or(Value::Null);
            vec![
                Value::Object(user_settings.clone()),
                scope(Scope::Project),
                scope(Scope::Local),
            ]
        };
        let inbound = |at: usize| layers.get(at).and_then(|l| l.get("crossSessionInbound"));
        if let Some(policy) = inbound_policy(inbound(0), inbound(1), inbound(2)) {
            user_settings.insert("crossSessionInbound".into(), policy.into());
        }
        let ultrathink_disabled =
            crate::ultrathink_keyword::is_ultrathink_disabled_for(&query_env, &layers);
        let advisor_off_at = crate::advisor::off_at(&query_env, &layers);
        self.with(|st| {
            st.ultrathink_disabled = ultrathink_disabled;
            st.advisor_off_at = advisor_off_at;
        });
        // A saved advisor stays in the file, and isn't passed on.
        if !crate::advisor::offered(advisor_off_at) {
            user_settings.shift_remove("advisorModel");
        }
        // Fable-class request models reject any advisor tool (API 400), so an
        // advisor re-armed from settings.json against a fable model is dropped
        // before `build_options` forwards it to the flag layer.
        // `this.advisorModel && this.model?.includes("fable")`: an empty
        // advisor is no advisor, and a model with no `includes` throws there
        // (S27d), so the start rejects before anything is written.
        let armed = self.with(|st| {
            st.advisor_model = user_settings
                .get("advisorModel")
                .and_then(Value::as_str)
                .map(str::to_owned);
            st.advisor_model.as_deref().is_some_and(|a| !a.is_empty())
        });
        let fable = if armed {
            match self.model_includes_fable() {
                Ok(f) => f,
                Err(e) => {
                    self.with(|st| st.start_error = Some(e));
                    return;
                }
            }
        } else {
            false
        };
        let advisor_cleared = self.with(|st| if fable { st.advisor_model.take() } else { None });
        if advisor_cleared.is_some() {
            user_settings.shift_remove("advisorModel");
            // CC 2.1.323: the disk clear re-reads the file rather than
            // writing back the copy read above.
            if let Err(e) = settings::drop_user_advisor_model(&self.cwd) {
                tracing::error!(target: log::SESSION, "[session.start] advisor-fable-incompatible clear failed: {e}");
            }
        }
        // TS broadcasts the event from a `setImmediate`. A session that
        // isn't restricted then awaits `bridgedMcpServers()`, so it lands
        // here, before `ready`; a restricted one reaches `ready` first.
        let restricted = self.opts.restricted_mode == Some(true);
        let advisor_event = |st: &mut State, prev: &String| {
            let ev = json!({"type": "advisor_disabled_on_model_change", "previousAdvisor": prev, "newModel": st.model});
            st.broadcast(ev);
        };
        if let Some(prev) = advisor_cleared.as_ref().filter(|_| !restricted) {
            self.with(|st| advisor_event(st, prev));
        }
        // `spinnerTipsConfig`: any `tipsFile` is read here, once, not per subscribe.
        let tips = crate::spinner_tips::SpinnerTipsConfig::from_settings(
            &user_settings,
            &paths::home_dir(),
        )
        .tips();
        // CC 2.1.332 — `spinnerVerbs` from user/project/local/managed settings,
        // cached at `start()` beside `tips` and sent on the `tips` frame.
        let spinner_verbs = events::normalize_spinner_verbs(
            resolve_spinner_verbs_setting(&self.cwd, user_settings.get("spinnerVerbs")).as_ref(),
        );
        self.with(|st| {
            st.tips = tips;
            st.spinner_verbs = spinner_verbs;
            st.queue_dispatch_asap = user_settings
                .get("queueDispatchMode")
                .and_then(Value::as_str)
                == Some("asap");
        });

        // An option `start()` can't read: TS throws while it builds the
        // options (`planModeInstructions.trim()`) or where the SDK prints
        // them, so `create` answers 500 with the error's name (S27d).
        if let Some(e) = self.opts.odd.start_error.clone() {
            self.with(|st| st.start_error = Some(e));
            return;
        }
        // Claude Code drops the whole sandbox over a value it can't read.
        if let Some(why) = create_options::sandbox_problem(&self.opts) {
            self.with(|st| st.start_error = Some(("Error", why)));
            return;
        }
        let mut options = self.build_options(&user_settings, config_root);
        options.agents = crate::db_agents::load_db_agents_for_options(&self.cwd); // A-P3.8
        // Resolve the resumed JSONL before anything can read it: `subscribe()`
        // and the stream route echo it on every `ready`. Synchronous (TS
        // awaits its `stat`s).
        if let Some(resume) = self.opts.resume.as_deref() {
            let base = crate::resumed_transcript::default_projects_base();
            let found = crate::resumed_transcript::find_resumed_transcript_path(
                resume,
                &self.cwd,
                &base.to_string_lossy(),
            );
            self.with(|st| st.resumed_transcript_file = found.clone());
        }
        let spawned = match Query::spawn(options).await {
            Ok(q) => Ok(q.into_parts()),
            // `query()` throws while it builds the argv (a fallback model
            // equal to the model, …): TS `start()` rejects, so `create` fails.
            Err(claudius_agent::AgentError::InvalidOptions(msg)) => {
                self.with(|st| st.start_error = Some(("Error", msg)));
                return;
            }
            Err(e) => Err(e.to_string()),
        };
        if let Ok((h, _)) = &spawned {
            *self.query.lock().unwrap_or_else(PoisonError::into_inner) = Some(h.clone());
        }
        self.with(|st| {
            // TS `this.query` is set even when the CLI then fails to spawn.
            st.has_query = true;
            let mut ready = self.ready_event(st);
            if let Some(p) = st.resumed_transcript_path() {
                ready["transcriptPath"] = json!(p);
            }
            if let Some(account) = st.account_pin.account_json() {
                ready["account"] = account;
            }
            st.broadcast(ready);
            if let Some(t) = st.title.clone() {
                st.broadcast(json!({"type": "session_title", "title": t}));
            }
            if st.goal.goal.is_some() {
                let ev = sessions_db::goal_event(&st.goal);
                st.broadcast(ev);
            }
            if let Some(prev) = advisor_cleared.as_ref().filter(|_| restricted) {
                advisor_event(st, prev);
            }
            tracing::debug!(
                target: log::SESS_LOAD,
                id = %self.id,
                resumeFrom = ?self.opts.resume,
                bufferLen = st.buffer.len(),
                title = ?st.title,
                "[sess-load] start.complete"
            );
        });
        let (handle, messages) = match spawned {
            Ok(parts) => parts,
            Err(message) => {
                // TS runs start()'s tail before the stream's error lands
                // (S27a). Its drain is left out: it pops the queue's head
                // into a CLI that never reads it (GF673).
                self.start_jsonl_watcher();
                self.warn_if_transcript_dir_broken();
                self.spawn_failed(message);
                return;
            }
        };

        // Input pump: the TS `inputQueue` AsyncIterable.
        if let Some(mut rx) = self
            .input_rx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let h = handle.clone();
            let abort = self.abort.clone();
            let effort = picks::picked_effort(&persisted);
            let me = self.arc();
            tokio::spawn(async move {
                // Before the first message, which would run without it.
                if let Some(level) = effort {
                    tokio::select! {
                        _ = me.apply_picked_effort(&h, &level) => {},
                        _ = abort.cancelled() => {},
                    }
                }
                drop(me);
                loop {
                    tokio::select! {
                        m = rx.recv() => match m {
                            Some(ToCli::Message(v)) => {
                                if h.send_user_message(&v).await.is_err() { break }
                            }
                            Some(ToCli::Interrupt(opts, sent)) => {
                                let _ = sent.send(h.send_interrupt(&opts).await);
                            }
                            None => break,
                        },
                        _ = abort.cancelled() => break,
                    }
                }
            });
        }

        let me = self.arc();
        tokio::spawn(async move { me.consume(messages).await });

        let (me, h) = (self.arc(), handle.clone());
        tokio::spawn(async move { me.offer_commands(&h).await });

        if self.permission_mode() == "auto" {
            let me = self.arc();
            tokio::spawn(async move {
                if let Ok(models) = handle.supported_models().await {
                    let m = me.effective_model();
                    me.leave_auto_if_model_unsupported(m.as_deref(), Some(&models), false)
                        .await;
                }
            });
        }
        // External writers (`claude --resume <id>` in a terminal) reach every
        // open tab without a manual refresh.
        self.start_jsonl_watcher();
        self.warn_if_transcript_dir_broken();
        if let Some(f) = on_started.take() {
            f(self);
        }
        // `drainQueueOnStart` (CC 2.1.316): a head the user stopped behind
        // stays queued, as the replaced Session would have left it.
        self.spawn_drain_queue_on_start();
    }

    /// A tab takes the commands it knows from the `init`, which the CLI sends
    /// with the first turn only: until then it refuses the user's own skills
    /// and plugin commands as unknown. So it gets the list the CLI started
    /// with first, as the message the CLI has for a changed one (GF1075).
    async fn offer_commands(&self, handle: &QueryHandle) {
        let Ok(commands) = handle.supported_commands().await else {
            return;
        };
        if events::command_names_from_changed(Some(&commands)).is_empty() {
            return;
        }
        // One that sends its `init` at once needs no stand-in.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        self.with(|st| {
            if st.done || st.latest_init.is_some() || st.first_commands.is_some() {
                return;
            }
            let ev = json!({"type": "sdk", "message": {
                "type": "system",
                "subtype": "commands_changed",
                "commands": commands,
                "uuid": uuid::Uuid::new_v4().to_string(),
                "session_id": self.id,
            }, "at": now_ms()});
            let ev = Arc::new(ev);
            st.fan_out(&ev);
            st.first_commands = Some(ev);
        });
    }

    /// A CLI that can't be launched. The SDK spawns on its own and reports
    /// the failure on the stream, so TS has broadcast `ready` by then and
    /// consume() ends on the error: the same events as [`Self::consume`]'s
    /// end.
    fn spawn_failed(&self, message: String) {
        self.with(|st| {
            st.launch_error = Some(message.clone());
            if !self.abort.is_cancelled() {
                // As on the stream's error (CC 2.1.311): the CLI is gone.
                st.broadcast(json!({"type": "error", "message": message, "sessionEnded": true}));
            }
            st.done = true;
            st.drain_pending_decisions("Aborted");
            st.turn_in_flight = false;
            st.broadcast_turn_status_if_changed();
        });
    }

    /// `startJsonlWatcher()` — watch the transcript's directory and resync
    /// (debounced, see [`jsonl_watch`]) when `<id>.jsonl` changes.
    ///
    /// Watches the directory the CLI writes the transcript to and
    /// [`Self::resync_from_disk`] reads it from,
    /// `<config>/projects/<sdk name>`. The TS app watches `projectRoot(cwd)`
    /// (`homedir()/.claude/projects/<encodeProjectDir(cwd)>`): the same
    /// directory, also through an account profile's symlinked `projects/`,
    /// except for cwds over 200 encoded chars (the SDK hashes the name) or a
    /// `CLAUDE_CONFIG_DIR` with its own `projects/`, where its watcher never
    /// fires.
    ///
    /// Best effort, like TS: if the directory doesn't exist yet the session
    /// runs without a watcher (subscribing still resyncs), and a watcher
    /// error stops it.
    /// `warnIfTranscriptDirBroken` (CC 2.1.354): a broken link or a file
    /// where this project's transcript folder should be (under
    /// `~/.claude/projects`) stops every save silently; the SDK only reports
    /// full-disk failures, at exit, without a path. Checked once per Session,
    /// off the caller (TS awaits a chain of `lstat`s), with a warning naming
    /// the entry.
    fn warn_if_transcript_dir_broken(&self) {
        if self.with(|st| std::mem::replace(&mut st.transcript_dir_checked, true)) {
            return;
        }
        let project_dir = paths::project_root(&self.cwd)
            .to_string_lossy()
            .into_owned();
        let stop_at = paths::claude_home().to_string_lossy().into_owned();
        let weak = self.weak.clone();
        let check = move || {
            let Some(problem) = transcript_dir::find_transcript_dir_problem(&project_dir, &stop_at)
            else {
                return;
            };
            let Some(s) = weak.upgrade() else { return };
            let ev = json!({
                "type": "sdk",
                "message": {
                    "type": "system",
                    "subtype": "informational",
                    "level": "warning",
                    "content": transcript_dir::transcript_dir_problem_notice(&problem),
                    "uuid": format!("transcript-dir-{}", s.id),
                    "session_id": s.id,
                },
            });
            s.broadcast(ev);
        };
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                rt.spawn_blocking(check);
            }
            Err(_) => check(),
        }
    }

    /// The TS says nothing, and spending goes on past the caps (GF1056).
    fn warn_if_limits_unreadable(&self) {
        let home = paths::home_dir().to_string_lossy().into_owned();
        let caps = crate::limits_store::caps_folder(&home, &self.cwd);
        let problems = [
            crate::limits_store::problem(&home, &caps),
            self.opts.odd.unread_caps.clone(),
        ];
        let problems: Vec<String> = problems.into_iter().flatten().collect();
        if problems.is_empty() {
            return;
        }
        self.broadcast(json!({
            "type": "sdk",
            "message": {
                "type": "system",
                "subtype": "informational",
                "level": "warning",
                "content": problems.join("\n"),
                "uuid": format!("limits-unreadable-{}", self.id),
                "session_id": self.id,
            },
        }));
    }

    fn start_jsonl_watcher(&self) {
        {
            let mut slot = self
                .jsonl_watcher
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !matches!(*slot, WatchSlot::Idle) {
                return;
            }
            *slot = WatchSlot::Starting;
        }
        let cwd = self.cwd.clone();
        let file_name = format!("{}.jsonl", self.id);
        let weak = self.weak.clone();
        let (fire_ref, error_ref) = (self.weak.clone(), self.weak.clone());
        let fire = move || Session::fire_jsonl_resync(&fire_ref);
        let on_error = move || {
            if let Some(s) = error_ref.upgrade() {
                s.stop_jsonl_watcher();
            }
        };
        // `FSEventStreamStart` can block for seconds (3-11 s measured on
        // macOS 27, for any path). libuv starts `fs.watch`'s stream on its own
        // thread, so TS `start()` never waits on it; neither does this. Events
        // before the stream is up are missed in both, and a subscribe resyncs
        // from disk anyway. A detached thread rather than `spawn_blocking`, so
        // a runtime shutting down doesn't wait for it either.
        let runtime = tokio::runtime::Handle::current();
        self.jsonl_watch_pending.fetch_add(1, Ordering::SeqCst);
        let started = std::thread::Builder::new()
            .name("jsonl-watch-start".into())
            .spawn(move || {
                let _rt = runtime.enter();
                // By the real path, as the CLI names it (GF803).
                let real = crate::sessions_list::resolved(&cwd);
                let dir = paths::sdk_projects_dir().join(paths::sdk_project_dir_name(&real));
                let watch = jsonl_watch::watch(&dir, &file_name, fire, on_error);
                let Some(s) = weak.upgrade() else { return };
                {
                    let mut slot = s
                        .jsonl_watcher
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    // Stopped meanwhile (`end()`): this watch is dropped unused.
                    if matches!(*slot, WatchSlot::Starting) {
                        *slot = watch.map_or(WatchSlot::Idle, |w| WatchSlot::Running { _watch: w });
                    }
                }
                s.jsonl_watch_pending.fetch_sub(1, Ordering::SeqCst);
            });
        if started.is_err() {
            *self
                .jsonl_watcher
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = WatchSlot::Idle;
            self.jsonl_watch_pending.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// The `scheduleJsonlResync` timer firing: resync, unless one is already
    /// running (then the timer re-arms) or the session is gone.
    fn fire_jsonl_resync(weak: &Weak<Session>) -> Fired {
        let Some(s) = weak.upgrade() else {
            return Fired::Gone;
        };
        if s.jsonl_resync_busy.load(Ordering::SeqCst) {
            return Fired::Busy;
        }
        // `void this.resyncFromDisk()`: it reads the file, so off the timer
        // task, which keeps coalescing events meanwhile.
        tokio::task::spawn_blocking(move || s.resync());
        Fired::Started
    }

    /// `stopJsonlWatcher()` — close the watcher and drop a pending resync.
    fn stop_jsonl_watcher(&self) {
        let slot = std::mem::replace(
            &mut *self
                .jsonl_watcher
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            WatchSlot::Idle,
        );
        drop(slot);
    }

    /// Whether the JSONL watcher is running (not still starting).
    pub fn watching_jsonl(&self) -> bool {
        matches!(
            *self
                .jsonl_watcher
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            WatchSlot::Running { .. }
        )
    }

    /// Waits until no watcher start is in flight (one that lost to `end()`
    /// included), then [`Self::watching_jsonl`].
    pub async fn wait_jsonl_watcher(&self) -> bool {
        while self.jsonl_watch_pending.load(Ordering::SeqCst) > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        self.watching_jsonl()
    }

    /// What [`Self::start_with`] reads of the transcripts it resumes: the
    /// history, the title, the cost checkpoint and the usage totals.
    fn load_history(&self) {
        self.with(|st| st.elsewhere.history_read_at = now_ms());
        if let Some(resume) = self.opts.resume.as_deref() {
            self.replay_transcript(resume);
        }
        let resume = self.opts.resume.as_deref();
        let seq = self.with(|st| st.title_seq);
        if let Some(t) = session_titles::start_title(&self.cwd, &self.id, resume) {
            self.apply_start_title(seq, t, resume);
        }
        // `seedUsageBaseline`, before the first subscriber's echo: the
        // checkpoint the resumed CLI restores, then the persisted row or a
        // one-time estimate from the resumed transcripts.
        if let Some(cp) =
            resume.and_then(|r| crate::sdk_cost_state::last_recorded_cost_state(r, &self.cwd))
        {
            self.with(|st| st.sdk_last_cumulative = cp);
        }
        if let Some(totals) = crate::usage_seed::seed_usage_totals(&self.cwd, &self.id, resume) {
            self.with(|st| st.usage_totals = totals);
        }
    }

    /// Replays `resume`'s transcript into the buffer (nothing when there's
    /// none or it can't be read).
    fn replay_transcript(&self, resume: &str) {
        // No transcript file yet → nothing to replay. The SDK's
        // `getSessionMessages` also returns [] for one it can't read (no
        // throw, so no TS error event), and decodes it lossily.
        let Some(file) = sessions_store::transcript_file(resume, Some(&self.cwd)) else {
            return;
        };
        // `if (this.resumeAt)`: the SDK has no by-uuid cutoff, so slice the
        // replay to what the model sees; an unknown uuid keeps it whole.
        let resume_at = self.resume_at();
        let read = crate::transcript_cache::live(&file, true, |all| {
            let cut = resume_at.and_then(|at| (0..all.len()).find(|&i| all.uuid(i) == at));
            let until = cut.map_or(all.len(), |i| i + 1);
            let messages = all.build(&(0..until).collect::<Vec<_>>())?;
            Ok((messages, all.facts().unwrap_or_default()))
        });
        let (historical, facts) = match read {
            Ok(read) => read,
            Err(e) => {
                tracing::debug!(target: log::SESSION, "[session] {}: transcript unreadable — {e}", self.id);
                return;
            }
        };
        tracing::debug!(
            target: log::SESS_LOAD,
            id = %self.id,
            resumeFrom = resume,
            cwd = %self.cwd,
            count = historical.len(),
            "[sess-load] start.resume loaded historical"
        );
        let mut carried: Option<i64> = None;
        // CC 2.1.327 — check whether the first loaded message's chain root
        // names a parent missing from the JSONL.
        let mut gap: Option<(ResumeGap, Option<i64>)> = None;
        if facts.cut_above {
            let mut earliest: Option<i64> = None;
            let mut leading_undated: i64 = 0;
            for m in &historical {
                let t = m
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(crate::js_date::date_parse);
                if let Some(t) = t {
                    earliest = Some(earliest.map_or(t, |e| e.min(t)));
                } else if earliest.is_none() {
                    leading_undated += 1;
                }
            }
            if let Some(ref mut e) = earliest
                && leading_undated > 0
            {
                *e -= leading_undated + 1;
                carried = Some(*e);
            }
            gap = Some((
                ResumeGap {
                    uuid: format!("resume-gap-{resume}"),
                    content: crate::session_manager::RESUME_GAP_NOTICE.to_owned(),
                },
                earliest,
            ));
        }
        // CC 2.1.330 — read fork lineage once before the loop so copied
        // messages carry `forkedFrom` and their `/loop` calls are marked
        // inherited without yielding mid-replay.
        let forked = facts.forked.clone();
        self.with(|st| {
            let kept = st.fork_lineage.entry(resume.to_owned());
            kept.or_insert_with(|| forked.clone());
        });
        self.with(|st| {
            let has_gap = gap.is_some();
            if let Some((rg, earliest)) = gap {
                let mut ev = json!({
                    "type": "sdk",
                    "message": {
                        "type": "system",
                        "subtype": "informational",
                        "level": "warning",
                        "content": rg.content,
                        "uuid": rg.uuid,
                        "session_id": self.id,
                    },
                });
                if let Some(a) = earliest {
                    ev["at"] = json!(a);
                }
                st.resume_gap = Some(rg);
                st.broadcast(ev);
            }
            for m in historical {
                // CC 2.1.332 — drop an engine copy of the line saved by an
                // earlier resume when we already placed our own above history.
                if has_gap && crate::session_manager::is_engine_resume_gap_notice(&m) {
                    continue;
                }
                // `Date.parse(ts)` (S27c).
                let parsed = m
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(crate::js_date::date_parse);
                let at = match parsed {
                    Some(p) => {
                        carried = Some(p);
                        Some(p)
                    }
                    None => carried.map(|c| {
                        carried = Some(c + 1);
                        c + 1
                    }),
                };
                let m = crate::fork_lineage::with_forked_from(m, &forked);
                // Disk-resident loops too, armed at their JSONL time.
                st.track_scheduled_loops(&m, at, false);
                let mut ev = json!({"type": "sdk", "message": m});
                if let Some(a) = at {
                    ev["at"] = json!(a);
                }
                st.broadcast(ev);
            }
        });
    }

    /// The `claude` this chat runs, for a subcommand of it: in the chat's
    /// folder, with its account.
    pub fn cli_command(&self, args: &[&str]) -> Option<tokio::process::Command> {
        let bin = self.opts.runtime.claude_bin.clone();
        let bin = bin.or_else(claudius_agent::binary::locate)?;
        let mut command = tokio::process::Command::new(bin);
        command
            .args(args)
            .current_dir(&self.cwd)
            .env_clear()
            .envs(self.query_env());
        Some(command)
    }

    /// The CLI's environment: `buildQueryEnv(envOverride, restrictedMode)`.
    fn query_env(&self) -> HashMap<String, String> {
        build_query_env(
            self.with(|st| st.account_env.clone()).as_ref().or(self
                .opts
                .runtime
                .env_override
                .as_ref()),
            self.opts.restricted_mode == Some(true),
        )
    }

    fn build_options(
        &self,
        user_settings: &Map<String, Value>,
        config_root: Option<String>,
    ) -> Options {
        let o = &self.opts;
        let restricted = o.restricted_mode == Some(true);
        let goal_append = self.with(|st| goal_system_prompt_append(&st.goal));
        let combined = join_system_prompt_appends(&[
            goal_append.as_str(),
            o.system_prompt_append.as_deref().unwrap_or(""),
        ]);

        let mut opts = Options {
            cwd: Some(PathBuf::from(&self.cwd)),
            model: self.model(),
            env: Some(self.query_env()),
            path_to_claude_code_executable: o.runtime.claude_bin.clone(),
            agent: self.with(|st| st.truthy_agent().map(str::to_owned)),
            fallback_model: o.fallback_model.clone(),
            permission_mode: Some(self.permission_mode()),
            include_partial_messages: true,
            include_hook_events: true,
            per_task_stop_affordance: Some(true),
            // SDK 0.3.339: where auto mode's safety check can't run, the CLI
            // asks `canUseTool` instead of refusing the call.
            ask_when_auto_mode_cannot_check: Some(true),
            forward_subagent_text: Some(true),
            agent_progress_summaries: Some(true),
            // `(promptSuggestionEnabled ?? promptSuggestions) !== false`
            prompt_suggestions: Some(
                user_settings
                    .get("promptSuggestionEnabled")
                    .filter(|v| !v.is_null())
                    .or_else(|| user_settings.get("promptSuggestions"))
                    .and_then(Value::as_bool)
                    != Some(false),
            ),
            allowed_tools: SESSION_ALLOWED_TOOLS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            thinking: Some(ThinkingConfig::Adaptive { display: None }),
            ..Default::default()
        };
        if !combined.is_empty() {
            opts.system_prompt = Some(SystemPrompt::Preset {
                append: Some(combined),
                exclude_dynamic_sections: None,
                snapshot: Some(false),
            });
        }
        if let Some(b) = o.max_budget_usd.filter(|b| *b > 0.0) {
            opts.max_budget_usd = Some(b);
        }
        if let Some(t) = o.task_budget_tokens.filter(|t| *t > 0.0) {
            opts.task_budget_total = Some(t);
        }
        if let Some(t) = o.max_turns.filter(|t| *t > 0.0) {
            opts.max_turns = Some(t);
        }
        opts.sandbox =
            create_options::sandbox(o).map(|sb| create_options::stricter_sandbox(sb, &self.cwd));
        if o.enable_1m_context == Some(true) {
            opts.betas = vec!["context-1m-2025-08-07".into()];
        }
        if o.persist_session == Some(false) {
            opts.persist_session = Some(false);
        }
        if let Some(dirs) = o.additional_directories.as_ref().filter(|d| !d.is_empty()) {
            opts.additional_directories = dirs.iter().map(PathBuf::from).collect();
        }
        if !restricted {
            let [rules, dirs] = crate::project_grants::for_chat(&self.cwd);
            opts.allowed_tools.extend(rules);
            let home = paths::home_dir();
            let base = PathBuf::from(&self.cwd);
            let full = |d: &String| match d.strip_prefix("~/") {
                Some(rest) => home.join(rest),
                None => base.join(d),
            };
            opts.additional_directories.extend(dirs.iter().map(full));
        }
        if let Some(p) = o
            .plan_mode_instructions
            .as_ref()
            .filter(|p| !js::trim(p).is_empty())
        {
            opts.plan_mode_instructions = Some(p.clone());
        }
        opts.project_config_root = config_root.map(PathBuf::from);
        if restricted {
            opts.disallowed_tools = RESTRICTED_MODE_DISALLOWED_TOOLS
                .iter()
                .map(|s| s.to_string())
                .collect();
        }
        // `settings` passthrough for the keys Claudius forwards.
        let mut fwd = Map::new();
        if let Some(v) = user_settings
            .get("includeCoAuthoredBy")
            .filter(|v| v.is_boolean())
        {
            fwd.insert("includeCoAuthoredBy".into(), v.clone());
        }
        if let Some(v) = user_settings.get("advisorModel").filter(|v| v.is_string()) {
            fwd.insert("advisorModel".into(), v.clone());
        }
        if let Some(v) = user_settings.get("workflowSizeGuideline").filter(|v| {
            matches!(
                v.as_str(),
                Some("unrestricted" | "small" | "medium" | "large")
            )
        }) {
            fwd.insert("workflowSizeGuideline".into(), v.clone());
        }
        if let Some(v) = crate::cross_session::of(user_settings) {
            fwd.insert("crossSessionInbound".into(), v.clone());
        }
        if !fwd.is_empty() {
            opts.settings = Some(js::stringify(&Value::Object(fwd)));
        }
        opts.enable_file_checkpointing = true;
        opts.tool_config = Some(json!({"askUserQuestion": {"previewFormat": "html"}}));
        if let Some(r) = &o.resume {
            opts.resume = Some(r.clone());
        } else {
            opts.session_id = Some(self.id.clone());
        }
        opts.resume_session_at = self.resume_at().map(str::to_owned);

        let weak = self.weak.clone();
        opts.can_use_tool = Some(Arc::new(SessionPermissions(weak.clone())));
        opts.on_elicitation = Some(Arc::new(SessionPermissions(weak.clone())));
        // MCP servers the engine would not load by itself: Claudius's user/local
        // scopes (settings files, which the engine never reads `mcpServers` from)
        // and, under an account profile, the terminal CLI's `~/.claude.json`.
        // Restricted sessions ignore settings files, so they get none.
        if !restricted {
            let engine_config_dir = opts
                .env
                .as_ref()
                .and_then(|e| e.get("CLAUDE_CONFIG_DIR").map(String::as_str));
            let bridged = crate::mcp_config::bridged_mcp_servers(&self.cwd, engine_config_dir);
            if !bridged.is_empty() {
                for (name, cfg) in bridged {
                    opts.mcp_servers
                        .insert(name, McpServerConfig::External(cfg));
                }
                opts.mcp_servers_delivery = Some(claudius_agent::options::Delivery::Initialize);
            }
        }
        opts.mcp_servers.insert(
            GOAL_MCP_SERVER_NAME.into(),
            McpServerConfig::Sdk(Arc::new(self.goal_mcp_server())),
        );
        opts.hooks = self.build_hooks();
        opts
    }

    fn goal_mcp_server(&self) -> ToolServer {
        let weak = self.weak.clone();
        ToolServer::new(
            GOAL_MCP_SERVER_NAME,
            "1.0.0",
            vec![ToolDef::new(
                "report_goal_achieved",
                GOAL_TOOL_DESCRIPTION,
                // Exactly what zod emits for `{summary: z.string().describe(…),
                // outcome: z.enum([…]).optional().describe(…)}` (key order
                // included): it goes out byte-for-byte in the initialize
                // manifest.
                json!({
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "properties": {
                        "summary": {"type": "string", "description": GOAL_TOOL_SUMMARY_DESCRIPTION},
                        "outcome": {
                            "description": GOAL_TOOL_OUTCOME_DESCRIPTION,
                            "type": "string",
                            "enum": ["achieved", "limit_reached"]
                        }
                    },
                    "required": ["summary"]
                }),
                move |args: Value| {
                    let weak = weak.clone();
                    async move {
                        // The McpServer checks the arguments against the zod
                        // shape before the handler runs.
                        let (summary, ended_by) = match goal_tool_args(&args) {
                            Ok(parsed) => parsed,
                            Err(message) => return ToolOutput::error(message),
                        };
                        let changed = match weak.upgrade() {
                            Some(s) => s.mark_goal_achieved(&summary, ended_by),
                            None => Ok(false),
                        };
                        match changed {
                            Ok(changed) => ToolOutput::text(goal_tool_reply(changed, ended_by)),
                            Err(e) => ToolOutput::error(e.to_string()),
                        }
                    }
                },
            )],
        )
        // SDK 0.3.248 per-server tool-call timeout (TS `timeout: 10_000`):
        // a stuck goal write can't hang a turn forever.
        .with_timeout(10_000)
    }

    fn build_hooks(&self) -> indexmap::IndexMap<String, Vec<HookMatcher>> {
        // Insertion order = TS `hooks` object order, so the CLI sees the
        // same `hook_<n>` ids the TS SDK would assign.
        let mut hooks = indexmap::IndexMap::new();
        let w = self.weak.clone();
        hooks.insert(
            "PreToolUse".into(),
            vec![HookMatcher::new(hook_fn(move |input: Value, _id| {
                let w = w.clone();
                async move {
                    let Some(s) = w.upgrade() else { return json!({"continue": true}) };
                    let tool = input.get("tool_name").and_then(Value::as_str).unwrap_or("");
                    let ti = input.get("tool_input");
                    // `file_path ?? notebook_path`: a `null` falls through too.
                    let target = ti
                        .and_then(|t| {
                            t.get("file_path")
                                .filter(|v| !v.is_null())
                                .or_else(|| t.get("notebook_path"))
                        })
                        .and_then(Value::as_str);
                    if let Some(t) = target
                        && ["Edit", "Write", "MultiEdit", "NotebookEdit"].contains(&tool)
                        && let Some(wt) = worktree_root_from_path(t)
                    {
                        s.broadcast_cwd(&wt, "worktree");
                    }
                    match s.with(|st| st.mid_turn_reminders.take()) {
                        None => json!({"continue": true}),
                        Some(extra) => {
                            json!({"continue": true, "hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": extra}})
                        }
                    }
                }
            }))],
        );
        // The limits on subagents and searches: this hook runs for every call,
        // whatever the mode and the rules, and one that fails blocks the call.
        if (0..2).any(|kind| self.tool_budget_cap(kind).is_some()) {
            let w = self.weak.clone();
            let limit = HookMatcher {
                matcher: Some("WebSearch|Task|Agent".into()),
                block_on_failure: true,
                ..HookMatcher::new(hook_fn(move |input: Value, id: Option<String>| {
                    let w = w.clone();
                    async move {
                        let tool = input.get("tool_name").and_then(Value::as_str);
                        let denied = match w.upgrade() {
                            Some(s) if tool.is_some() => {
                                let key = id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                                s.over_tool_budget(tool.unwrap_or(""), key)
                            }
                            _ => Some("This session has ended.".to_owned()),
                        };
                        match denied {
                            None => json!({"continue": true}),
                            Some(why) => json!({"continue": true, "hookSpecificOutput": {
                                "hookEventName": "PreToolUse",
                                "permissionDecision": "deny",
                                "permissionDecisionReason": why,
                            }}),
                        }
                    }
                }))
            };
            hooks
                .entry("PreToolUse".into())
                .or_insert_with(Vec::new)
                .push(limit);
        }
        // The post-write snapshot behind the linter-modified-file reminder.
        let w = self.weak.clone();
        hooks.insert(
            "PostToolUse".into(),
            vec![HookMatcher::new(hook_fn(move |input: Value, _id| {
                let w = w.clone();
                async move {
                    if let Some(target) = crate::reminders::post_write_target(&input)
                        && let Some(hex) = crate::reminders::file_sha256_async(target).await
                        && let Some(s) = w.upgrade()
                    {
                        s.with(|st| st.post_write_snapshots.record(target, hex));
                    }
                    json!({"continue": true})
                }
            }))],
        );
        let w = self.weak.clone();
        hooks.insert(
            "CwdChanged".into(),
            vec![HookMatcher::new(hook_fn(move |input: Value, _id| {
                let w = w.clone();
                async move {
                    if let (Some(s), Some(cwd)) = (
                        w.upgrade(),
                        input
                            .get("new_cwd")
                            .and_then(Value::as_str)
                            .filter(|c| !c.is_empty()),
                    ) {
                        let source = if input.get("agent_id").is_some_and(js::truthy) {
                            "subagent"
                        } else {
                            "cd"
                        };
                        s.broadcast_cwd(cwd, source);
                    }
                    json!({"continue": true})
                }
            }))],
        );
        let w = self.weak.clone();
        hooks.insert(
            "PostModelSwitch".into(),
            vec![HookMatcher::new(hook_fn(move |input: Value, _id| {
                let w = w.clone();
                async move {
                    if let Some(s) = w.upgrade() {
                        s.on_post_model_switch(&input).await;
                    }
                    json!({"continue": true})
                }
            }))],
        );
        hooks
    }

    async fn on_post_model_switch(&self, input: &Value) {
        let source = input.get("source").and_then(Value::as_str).unwrap_or("");
        if !matches!(source, "auto" | "resume" | "sdk") {
            return;
        }
        let Some(to) = input
            .get("to_model")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let current = self.model();
        if Some(to) == input.get("from_model").and_then(Value::as_str)
            || Some(to) == current.as_deref()
        {
            return;
        }
        self.with(|st| {
            st.model = Some(to.to_owned());
            st.model_raw = None;
        });
        let off = self
            .leave_auto_if_model_unsupported(Some(to), None, false)
            .await;
        let mut ev = json!({"type": "model_changed", "model": to, "source": source});
        if let Some(o) = off {
            ev["autoModeOffFor"] = json!(o);
        }
        self.broadcast(ev);
        // The model moved without `set_model` (notably `resume`, where the
        // SDK resolves it from the transcript) — drop an incompatible advisor.
        self.enforce_advisor_model_compatibility(Some(to)).await;
        if source != "auto" {
            let title = self.title();
            let _ = sessions_db::upsert_session(&self.id, &self.cwd, Some(to), title.as_deref());
        }
    }

    /// `setEffort(level, keepUltracode, sessionOnly)`: the live override goes
    /// through `applyFlagSettings` (the flag layer, above user/project
    /// settings, below managed policy); unless it's "auto" (the writer can't
    /// delete) or session-only, the pick is also saved to user settings the
    /// way `/effort` saves it, so a resume keeps it. Levels pass through: the
    /// CLI validates them against the model. Errors are swallowed, like TS.
    pub async fn set_effort(&self, level: &str, keep_ultracode: bool, session_only: bool) {
        let Some(h) = self.handle() else {
            return;
        };
        self.keep_effort_pick(level);
        let settings = effort::build_effort_flag_settings(level, keep_ultracode);
        let _ = h.apply_flag_settings(settings.clone()).await;
        if !settings["effortLevel"].is_null() && !session_only {
            let _ = h
                .update_settings(
                    "userSettings",
                    json!({"effortLevel": settings["effortLevel"]}),
                )
                .await;
        }
        // Report what the CLI settled on: "auto" resolves to the model
        // default or the saved level, and an explicit pick can be capped.
        self.refresh_applied_effort();
    }

    /// `clearTodos(reason)`: drop the to-do list — the user's Clear, or the
    /// stale / all-completed auto-clears. Always advances the cutoff,
    /// persists `todosClearedAt` (best effort) and broadcasts the empty
    /// snapshot, even when the list is already gone: a client may be
    /// showing a list it rebuilt from replayed tool uses. Only the
    /// automatic clears of a non-empty list announce themselves with
    /// `todos_auto_cleared`.
    pub fn clear_todos(&self, reason: TodosClearReason) {
        // The cutoff, the clear and its broadcast in one step: a list written
        // meanwhile is either cleared by it or shown after it. Saved after
        // that, so a slow database holds up nothing else.
        let (at, nth, prev_count) = self.with(|st| {
            let at = now_ms();
            st.todo_clears += 1;
            let prev = st.latest_todos.as_ref().map_or(0, Vec::len);
            st.latest_todos = None;
            st.latest_todos_at = at as f64;
            st.pending_task_creates.clear();
            st.turns_since_todo_write = 0;
            st.reset_todo_progress();
            st.todos_stale = false;
            st.tool_uses_since_todo_touch = 0;
            st.broadcast(json!({"type": "session_snapshot", "todos": [], "todosStale": false}));
            if reason != TodosClearReason::Manual && prev > 0 {
                st.broadcast(
                    json!({"type": "todos_auto_cleared", "reason": reason.as_str(), "count": prev}),
                );
            }
            (at, st.todo_clears, prev)
        });
        self.save_todos_cleared(nth, at);
        tracing::debug!(
            target: log::SESS_LOAD,
            id = %self.id,
            reason = reason.as_str(),
            prevCount = prev_count,
            "[sess-load] clearTodos"
        );
    }

    /// The time of the `nth` clear. The database ends with the last one's,
    /// whichever gets to it last (GF919).
    fn save_todos_cleared(&self, nth: u64, at: i64) {
        let saved = crate::blocking::lock(&self.todos_clear_saved);
        let mut saved = saved.unwrap_or_else(PoisonError::into_inner);
        if nth > *saved {
            *saved = nth;
            let mut patch = Map::new();
            patch.insert("todosClearedAt".into(), json!(at));
            let _ = sessions_db::merge_session_state(&self.cwd, &self.id, patch);
        }
    }

    /// `updateTodoItem(itemId, action)`: the user marks one item done,
    /// reopened or active, or deletes it. Edits the list in place, bumps
    /// the cutoff (a racing older write can't undo it), records the
    /// override (persisted best effort, so a restart re-applies it over
    /// the replayed transcript) and repaints every tab. Errors: `"invalid
    /// item id"` (empty), `"no active todo list"` (none or empty), `"item
    /// not found"`.
    pub fn update_todo_item(
        &self,
        item_id: &str,
        action: TodoItemAction,
    ) -> Result<(), &'static str> {
        if item_id.is_empty() {
            return Err("invalid item id");
        }
        let at = now_ms();
        let status = action.override_status();
        self.with(|st| {
            let Some(list) = st.latest_todos.as_mut().filter(|l| !l.is_empty()) else {
                return Err("no active todo list");
            };
            if !list.iter().any(|t| todo_has_id(t, item_id)) {
                return Err("item not found");
            }
            if status == "deleted" {
                list.retain(|t| !todo_has_id(t, item_id));
            } else {
                for t in list.iter_mut().filter(|t| todo_has_id(t, item_id)) {
                    t["status"] = json!(status);
                }
            }
            st.latest_todos_at = at as f64;
            st.manual_todo_overrides.insert(item_id.to_owned(), status);
            st.persist_todo_overrides();
            let todos = st.latest_todos.clone().unwrap_or_default();
            let stale = st.todos_stale;
            st.broadcast(json!({"type": "session_snapshot", "todos": todos, "todosStale": stale}));
            Ok(())
        })
    }

    /// The user's live per-item overrides, in insertion order.
    pub fn manual_todo_overrides(&self) -> Vec<(String, &'static str)> {
        self.with(|st| {
            st.manual_todo_overrides
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect()
        })
    }

    /// `setAgent(name)`: switch the main-thread agent mid-session through
    /// `applyFlagSettings` (`null` resets to the default agent) and tell every
    /// tab. A no-op without a live query. A failed apply is swallowed: the
    /// name is still recorded and broadcast.
    pub async fn set_agent(&self, name: Option<&str>) {
        // A failed launch leaves a query in TS, whose apply just fails.
        if !self.with(|st| st.has_query) {
            return;
        }
        if let Some(h) = self.handle() {
            let _ = h.apply_flag_settings(json!({"agent": name})).await;
        }
        // `name ?? undefined`: only null clears it; "" is kept (and then
        // reads as no agent wherever it's spread).
        self.with(|st| st.agent = name.map(str::to_owned));
        self.broadcast(json!({"type": "agent_changed", "agent": name}));
        // CC 2.1.334 — keep the agent record current so a resume (or a `/fork`
        // of this session) gets the agent the user switched to or cleared.
        crate::session_manager::record_session_agent(&self.id, name);
    }

    /// `submitFeedback(description, surface = "claudius", attachTranscript =
    /// false)`: forward feedback to Anthropic through the CLI's undocumented
    /// `submit_feedback` control request, with `surface` and
    /// `attach_transcript` (the CLI then packages the transcript). Whether
    /// the CLI accepted it, and why not when it refused (its reply read by
    /// `interpretFeedbackResponse`); not forwarded, with no reason, without a
    /// query or when the request fails. The caller (`/api/feedback`, G10)
    /// keeps its own copy either way.
    pub async fn submit_feedback(
        &self,
        description: &str,
        surface: Option<&str>,
        attach_transcript: bool,
    ) -> crate::feedback_refusal::FeedbackForward {
        let Some(h) = self.handle() else {
            return Default::default();
        };
        let opts = claudius_agent::FeedbackOptions {
            surface: Some(
                surface
                    .unwrap_or(crate::feedback_survey::FEEDBACK_SURFACE)
                    .to_owned(),
            ),
            attach_transcript: Some(attach_transcript),
            ..Default::default()
        };
        match h.submit_feedback(description, &opts).await {
            Ok(res) => {
                let out = crate::feedback_refusal::interpret_feedback_response(&res);
                // CC 2.1.319: a refusal (with the server's reason) stops the
                // nudge; a failure without one is only connectivity.
                if !out.forwarded && out.reason.is_some() {
                    self.feedback_survey().note_refused();
                }
                out
            }
            Err(_) => Default::default(),
        }
    }

    fn feedback_survey(&self) -> Arc<crate::feedback_survey::FeedbackSurvey> {
        self.with(|st| st.feedback_survey.clone())
            .unwrap_or_else(crate::feedback_survey::FeedbackSurvey::global)
    }

    /// `maybeOfferFeedbackSurvey(message)` after every `result`: now and then,
    /// tell every tab to show the feedback nudge. The decision is in
    /// [`FeedbackSurvey::maybe_offer`](crate::feedback_survey::FeedbackSurvey::maybe_offer).
    /// Off the consume loop, as in TS: the provider comes from the CLI.
    fn maybe_offer_feedback_survey(&self, result: &Value) {
        let saw_user_input = self.with(|st| st.saw_user_input);
        let survey = self.feedback_survey();
        if !survey.could_offer(result, saw_user_input) {
            return;
        }
        let me = self.arc();
        let result = result.clone();
        tokio::spawn(async move {
            // CC 2.1.319: not on a provider the survey can't be sent from.
            let provider = me.survey_api_provider().await;
            if crate::feedback_survey::survey_allowed_for_provider(provider.as_deref())
                && survey.maybe_offer(&result, saw_user_input, &me.cwd)
            {
                me.broadcast(crate::feedback_survey::feedback_survey_event(&me.id));
            }
        });
    }

    /// `accountInfo().apiProvider`, asked once per session; `None` when it
    /// isn't a string or the CLI can't say.
    async fn survey_api_provider(&self) -> Option<String> {
        if let Some(known) = self.with(|st| st.survey_api_provider.clone()) {
            return known;
        }
        let provider = match self.handle() {
            Some(h) => h.account_info().await.ok().and_then(|info| {
                info.get("apiProvider")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            }),
            None => None,
        };
        self.with(|st| st.survey_api_provider = Some(provider.clone()));
        provider
    }

    /// Replace the process-wide feedback throttle and roll for this session
    /// (tests pin them).
    pub fn set_feedback_survey(&self, survey: Arc<crate::feedback_survey::FeedbackSurvey>) {
        self.with(|st| st.feedback_survey = Some(survey));
    }

    /// `setFast(enabled)`: fast mode (accelerated decoding on supported
    /// models) through `applyFlagSettings`. Orthogonal to effort, so the
    /// applied effort isn't refreshed. Not persisted: a resume starts with it
    /// off. Unsupported models are left to the CLI; errors are swallowed.
    pub async fn set_fast(&self, enabled: bool) {
        let Some(h) = self.handle() else {
            return;
        };
        let _ = h.apply_flag_settings(json!({"fastMode": enabled})).await;
    }

    /// `void this.setFast(false)` from `broadcast()` (CC 2.1.300): the
    /// engine retries a credits-refused fast request without fast but leaves
    /// the flag on, so every later request would be refused and re-sent.
    fn spawn_fast_off(&self) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let me = self.arc();
            rt.spawn(async move { me.set_fast(false).await });
        }
    }

    /// `setUltracode(enabled)`: ultracode (Dynamic Workflows: `xhigh` plus
    /// standing workflow orchestration) through `applyFlagSettings`. The CLI
    /// owns the preconditions (Workflows enabled, an `xhigh`-capable model).
    /// Not persisted. Refreshes the applied effort, which it can move.
    pub async fn set_ultracode(&self, enabled: bool) {
        let Some(h) = self.handle() else {
            return;
        };
        let _ = h.apply_flag_settings(json!({"ultracode": enabled})).await;
        self.refresh_applied_effort();
    }

    /// The style that `name` means, as Claude Code spells it, or why there is
    /// none. The TS saves any name, and a wrong one leaves the chat in the
    /// default style (GF843).
    pub async fn find_output_style(&self, name: &str) -> Result<String, String> {
        let names = |v: Result<Value, _>| -> Option<Vec<String>> {
            let v: Value = v.map_err(|_: claudius_agent::AgentError| ()).ok()?;
            let list = v.get("available_output_styles")?.as_array()?;
            let names = list.iter().filter_map(Value::as_str);
            Some(names.map(str::to_owned).collect())
        };
        let mut all = vec![];
        if let Some(h) = self.handle() {
            all = names(h.initialization_result().await).unwrap_or_default();
            if crate::output_styles::resolve(name, &all).is_none()
                // One may have been written since.
                && let Some(now) = names(h.reload_output_styles().await)
            {
                all = now;
            }
        }
        crate::output_styles::resolve(name, &all).ok_or_else(|| {
            if all.is_empty() {
                all = crate::output_styles::BUILT_IN.map(str::to_owned).into();
            }
            format!(
                "There is no output style \"{name}\". Available: {}",
                all.join(", ")
            )
        })
    }

    /// `setOutputStyle(name)`: live-apply through
    /// `updateSettings("localSettings", {outputStyle})` (best effort, and
    /// skipped without a CLI), then persist to the same file, the `local`
    /// scope (`.claude/settings.local.json`), so the two never disagree. A
    /// settings file that doesn't read or write is the error, as its message.
    pub async fn set_output_style(&self, name: &str) -> Result<String, String> {
        if let Some(h) = self.handle() {
            let _ = h
                .update_settings("localSettings", json!({"outputStyle": name}))
                .await;
        }
        // `{...current, outputStyle: name}`: an existing key keeps its place.
        settings::with_settings_lock(Scope::Local, &self.cwd, || {
            let mut current =
                settings::read_for_save_map(Scope::Local, &self.cwd).map_err(|e| e.to_string())?;
            current.insert("outputStyle".into(), json!(name));
            settings::write_settings(Scope::Local, &self.cwd, &current).map_err(|e| e.to_string())
        })?;
        Ok(name.to_owned())
    }

    /// `void this.refreshAppliedEffort()`: read `applied.effort` from the
    /// CLI's `get_settings` and broadcast it as `effort_applied`, even when
    /// unchanged (the client clears its mirror on a pick and waits for this).
    /// Fire and forget; the sequence number is taken now, so of two quick
    /// refreshes only the later one's reply lands. A failed request, a stale
    /// reply or an unusable value leaves the state alone.
    fn refresh_applied_effort(&self) {
        let Some(h) = self.handle() else {
            return;
        };
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let seq = self.with(|st| {
            st.applied_effort_seq += 1;
            st.applied_effort_seq
        });
        let weak = self.weak.clone();
        rt.spawn(async move {
            let Ok(response) = h.get_settings().await else {
                return;
            };
            let Some(s) = weak.upgrade() else {
                return;
            };
            s.settings_reply(&response);
            s.with(|st| {
                if st.applied_effort_seq != seq {
                    return;
                }
                let Some(effort) = effort::parse_applied_effort(&response) else {
                    return;
                };
                st.applied_effort = Some(effort.clone());
                st.broadcast(json!({"type": "effort_applied", "effort": effort}));
            });
        });
    }

    /// Says once which settings files the CLI doesn't use, and again when
    /// that changes ([`crate::settings_check::notice`]).
    fn settings_reply(&self, response: &Value) {
        let notice = crate::settings_check::notice(response);
        self.with(|st| {
            if st.settings_notice == notice {
                return;
            }
            st.settings_notice.clone_from(&notice);
            if let Some(text) = notice {
                let message = crate::settings_check::notice_message(&self.id, &text);
                st.broadcast(json!({"type": "sdk", "message": message}));
            }
        });
    }

    fn broadcast_cwd(&self, cwd: &str, source: &str) {
        self.with(|st| st.broadcast_cwd(cwd, source));
    }

    // ────────────────────────────── consume ──────────────────────────────

    /// Reads the CLI's messages to their end. A panic ends this chat only.
    async fn consume(
        self: Arc<Self>,
        messages: mpsc::UnboundedReceiver<Result<Value, claudius_agent::AgentError>>,
    ) {
        let read = AssertUnwindSafe(self.clone().read_messages(messages));
        if read.catch_unwind().await.is_err() {
            tracing::error!(target: log::SESSION, "[session] {} ended: its reader panicked", self.id);
            self.with(State::crash);
            self.keep_untaken_now();
            self.close_cli_soon();
        }
    }

    async fn read_messages(
        self: Arc<Self>,
        mut messages: mpsc::UnboundedReceiver<Result<Value, claudius_agent::AgentError>>,
    ) {
        let mut saw_error = false;
        let mut saw_result = false;
        while let Some(item) = messages.recv().await {
            match item {
                Ok(msg) => {
                    saw_result |= msg.get("type").and_then(Value::as_str) == Some("result");
                    self.on_message(msg).await
                }
                Err(e) => {
                    if !self.abort.is_cancelled() && !self.with(|st| st.crashed) {
                        let message = e.to_string();
                        // CC 2.1.311 — the stream ended, so the CLI is gone
                        // (`done` follows below). The flag tells the client to
                        // send a message to restart it instead of leaving a
                        // bare "process exited" line.
                        self.broadcast(
                            json!({"type": "error", "message": message, "sessionEnded": true}),
                        );
                        saw_error = true;
                        // A thrown 529 / 401 counts like the synthetic message.
                        self.with(|st| {
                            for ev in st.nudges.observe_thrown(&message, st.model.as_deref()) {
                                st.broadcast(ev);
                            }
                        });
                    }
                    break;
                }
            }
        }
        // In one step with `done`: whoever finds the chat ended, a restart
        // first of all, finds the queue complete.
        let order = self.ordered();
        let kept = self.keep_untaken(&order);
        self.with(|st| {
            st.done = true;
            st.drain_pending_decisions("Aborted");
            st.turn_in_flight = false;
            st.broadcast_turn_status_if_changed();
            // The synthetic `session_idle`: no `result`, no error, no abort.
            if !saw_result && !saw_error && !st.crashed && !self.abort.is_cancelled() {
                st.bus.synthetic_idle(st.subs.len(), st.title.as_deref());
            }
        });
        if kept {
            self.queue_changed();
        }
    }

    /// `{"type": "claudius_test_panic", "where": "lock" | "reader"}` from the
    /// tests' CLI. Debug builds only: a release build has no such switch.
    #[cfg(debug_assertions)]
    fn test_panic(&self, msg: &Value) {
        if msg["type"] == "claudius_test_panic" {
            match msg["where"].as_str() {
                Some("lock") => self.with(|_| -> () { panic!("asked for by a test") }),
                _ => panic!("asked for by a test"),
            }
        }
    }

    /// The same under the lock, for a caller that isn't the reader.
    #[doc(hidden)]
    #[cfg(debug_assertions)]
    pub fn panic_under_lock(&self) {
        self.test_panic(&json!({"type": "claudius_test_panic", "where": "lock"}));
    }

    async fn on_message(&self, msg: Value) {
        #[cfg(debug_assertions)]
        self.test_panic(&msg);
        // CC 2.1.332 — drop the engine's duplicate resume-gap informational
        // message when this session already shows its own row above history.
        if self.with(|st| st.resume_gap.is_some())
            && crate::session_manager::is_engine_resume_gap_notice(&msg)
        {
            return;
        }
        // CC 2.1.323 — mark results of calls the user denied as
        // `user-rejected` (the engine stamps a host deny `permission-rule`).
        // Everything below, the broadcast and its buffered copy included,
        // sees the stamped message.
        let mut msg = self
            .with(|st| stamp_user_rejected_tool_results(msg, &mut st.user_rejected_tool_use_ids));
        let mtype = msg
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let subtype = msg
            .get("subtype")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        // `/model <id>` typed in chat: the CLI echoes "Set model to <id>".
        let chat_model = (mtype == "system" && subtype == "local_command_output")
            .then(|| crate::session_consume::set_model_target(msg.get("content")))
            .flatten();
        let result_msg = (mtype == "result").then(|| msg.clone());
        // The loop tracker and the Read-path tracking read the message on
        // their own (TS runs them right after the broadcast); here first, so
        // the message can move.
        let read_paths = crate::read_paths::extract_read_paths(&msg);
        let thinking_replay_error = recovery::is_replay_error(&msg);
        let nudge_signals = crate::detectors::Observed::of(&msg);
        let rate_limit_hit = crate::account_pinning::is_rate_limit_hit_sdk_message(&msg);
        self.with(|st| {
            st.note_taken(&msg);
            st.note_own_turn(&msg);
            if mtype == "system"
                && subtype == "status"
                && let Some(mode) = msg.get("permissionMode").and_then(Value::as_str)
            {
                st.planning = mode == "plan";
            }
            st.track_scheduled_loops(&msg, None, false);
            st.recent_read_paths.extend(read_paths);
        });
        let seen = self.with(|st| st.read_times.note(&msg));
        for path in seen {
            // The time is the file's right after the read: Claude hasn't seen
            // what is written later (GF820).
            let modified = tokio::time::timeout(READ_TIME, tokio::fs::metadata(&path)).await;
            let modified = modified.ok().and_then(|m| m.ok()?.modified().ok());
            self.with(|st| st.read_times.set(path, modified));
        }
        let moved_to = self.with(|st| st.keep_root(&mut msg));
        // A live `system/init` runs its hooks inside the broadcast (S28a).
        self.broadcast(json!({"type": "sdk", "message": msg}));
        if let Some(cwd) = moved_to {
            self.broadcast_cwd(&cwd, "resync");
        }
        // The thinking-block replay 400 arrives as a synthetic assistant
        // "API Error: …" message, then the turn ends with the poisoned turn
        // still at the tail: rewind past it (at most once per query).
        if thinking_replay_error {
            self.schedule_thinking_replay_recovery();
        }
        // The Opus overload, long-context credits and auth-failed nudges.
        let enable_1m = self.opts.enable_1m_context == Some(true);
        self.with(|st| {
            for ev in st
                .nudges
                .observe(nudge_signals, st.model.as_deref(), enable_1m)
            {
                st.broadcast(ev);
            }
        });
        if rate_limit_hit {
            self.note_account_auto_rotate_observation();
        }
        // B2.3: compaction strips the CLI's readFileState cache. Re-seed it
        // off the consume loop, which must keep draining.
        if mtype == "system" && subtype == "compact_boundary" {
            let me = self.arc();
            tokio::spawn(async move { me.reseed_read_paths_after_compact().await });
        }
        if let Some(new_model) = chat_model
            && self.model().as_deref() != Some(new_model.as_str())
        {
            self.with(|st| {
                st.model = Some(new_model.clone());
                st.model_raw = None;
            });
            self.keep_model_pick(Some(&json!(new_model)));
            let off = self
                .leave_auto_if_model_unsupported(Some(&new_model), None, false)
                .await;
            let mut ev =
                json!({"type": "model_changed", "model": new_model, "source": "chat_command"});
            if let Some(o) = off {
                ev["autoModeOffFor"] = json!(o);
            }
            self.broadcast(ev);
            let title = self.title();
            let _ = sessions_db::upsert_session(
                &self.id,
                &self.cwd,
                Some(&new_model),
                title.as_deref(),
            );
            self.persist_sticky_model(Some(&json!(new_model))).await;
        }

        if let Some(result) = result_msg {
            // CC 2.1.309 — the turn's transcript now exists; land a rename
            // that couldn't reach it earlier (fire and forget).
            {
                let me = self.arc();
                tokio::spawn(async move { me.flush_pending_title_mirror().await });
            }
            // The turn boundary is the mid-session MCP poll point
            // (`recheckMcpStatusMidSession`, throttled).
            crate::mcp_notices::recheck_mid_session(self.arc());
            let clean = subtype == "success" && result.get("is_error") != Some(&Value::Bool(true));
            // In one step with the turn's end: a message that comes in between
            // would queue behind rows that wait for it.
            let order = (!clean).then(|| self.ordered());
            let (recovering, stopped) = self.with(|st| {
                if !st.recovering {
                    st.turn_inputs_done(&result);
                }
                (st.recovering, std::mem::take(&mut st.stopped))
            });
            let (totals, todo_clear, theirs, more) = self.with(|st| {
                st.turn_in_flight = false;
                st.broadcast_turn_status_if_changed();
                let totals = self.fold_usage(st, &result);
                let next = crate::session_consume::queued_turns(result.get("queued_turn_count"));
                // The turn after this one is the user's when a message of
                // theirs came in meanwhile and still waits in the CLI.
                let more = next > 0.0;
                let next_is_theirs = std::mem::take(&mut st.sent_mid_turn) && more;
                let theirs = std::mem::replace(&mut st.turn_is_theirs, next_is_theirs);
                if next != st.sdk_queued_turns {
                    st.sdk_queued_turns = next;
                    let ev = st.queue_event(&self.id);
                    st.broadcast(ev);
                }
                if st.plan_awaiting_verify {
                    st.plan_awaiting_verify = false;
                    st.queue_reminder(verify_plan_reminder_body());
                }
                // `maybeAutoSyncTodosOnTurnEnd`, under the lock that ends
                // the turn: TS runs it before serving anything else, so a
                // prompt sent on the idle can't miss its `todos-current`.
                let todo_clear = (subtype == "success")
                    .then(|| st.todos_turn_end())
                    .flatten();
                (totals, todo_clear, theirs, more)
            });
            if let Some(order) = order
                && !recovering
            {
                if stopped {
                    // What was queued after the Stop goes out.
                    self.spawn_drain_queue_after_success(false, more);
                } else {
                    self.hold_queue(&order);
                }
            }
            if let Some(t) = totals {
                let _ = sessions_db::save_session_usage(&self.cwd, &self.id, &t);
            }
            // `touchSession`: the sessions index sorts newest-active first.
            let _ = sessions_db::touch_session(&self.cwd, &self.id);
            self.maybe_offer_feedback_survey(&result);
            self.with(|st| {
                if let Some(ev) = st.nudges.note_sign_in_ending(&result, now_ms() as f64) {
                    st.broadcast(ev);
                }
            });
            if subtype == "success" {
                // A clean turn clears the consecutive-recovery budget. An
                // API-error turn, the thinking-replay 400 included, also ends
                // with `subtype: "success"`, plus `is_error: true`
                // (CC 2.1.318): counting it would reset the cap every time.
                // So would the end of the turn that is being recovered.
                if clean && !recovering {
                    self.manager().note_thinking_recovery_success(&self.id);
                }
                self.spawn_plan_usage();
                // Its clear, before the drain so a drained queued turn
                // carries its `todos-current` reminder.
                if let Some(reason) = todo_clear {
                    self.clear_todos(reason);
                }
                if clean {
                    self.spawn_drain_queue_after_success(theirs, more);
                }
            }
        }
    }

    /// After a successful turn: `get_usage` (behaviors skipped) becomes
    /// `plan_usage`, or `plan_usage_unavailable` when it fails. Fire and
    /// forget, like the TS IIFE.
    fn spawn_plan_usage(&self) {
        let Some(h) = self.handle() else {
            return;
        };
        let weak = self.weak.clone();
        tokio::spawn(async move {
            let ev = match h.get_usage(true).await {
                Ok(usage) => crate::session_consume::plan_usage_event(&usage, now_ms()),
                Err(_) => Some(json!({"type": "plan_usage_unavailable"})),
            };
            if let (Some(ev), Some(s)) = (ev, weak.upgrade()) {
                s.broadcast(ev);
            }
        });
    }

    /// `foldUsageFromResult` (under the lock) → totals to persist.
    fn fold_usage(&self, st: &mut State, result: &Value) -> Option<UsageTotals> {
        let (totals, last) =
            sessions_db::fold_result_into_usage(&st.usage_totals, &st.sdk_last_cumulative, result)?;
        st.usage_totals = totals;
        st.sdk_last_cumulative = last;
        let totals = st.usage_totals();
        st.broadcast(json!({"type": "usage_snapshot", "usage": totals.to_json()}));
        Some(totals)
    }

    // ───────────────────────────── subscribe ─────────────────────────────

    /// `subscribe(fn, {tail, tabId})`.
    pub fn subscribe(&self, tail: Option<usize>, tab_id: Option<String>) -> Subscription {
        self.subscribe_with(tail, tab_id, &[])
    }

    /// `resumedTranscriptPath()`: for a resumed session, the engine
    /// transcript holding the turns from before its last compaction, home
    /// shortened to `~`. Display only; the stream route echoes it on its
    /// trailing `ready` (CC 2.1.301).
    pub fn resumed_transcript_path(&self) -> Option<String> {
        self.with(|st| st.resumed_transcript_path())
    }

    /// CC 2.1.327 — the cut-history notice for this resume, if any.
    pub fn resume_gap_notice(&self) -> Option<ResumeGap> {
        self.with(|st| st.resume_gap.clone())
    }

    /// `subscribe` plus events delivered right after the synchronous replay
    /// and before the async extras (the stream route's trailing `ready`).
    pub fn subscribe_with(
        &self,
        tail: Option<usize>,
        tab_id: Option<String>,
        post_sync: &[Value],
    ) -> Subscription {
        let (tx, rx) = mpsc::unbounded_channel::<Arc<Value>>();
        let (sub_id, count) = self.with(|st| {
            let (events, start_idx, more) = replay_buffer::window(&st.buffer, tail);
            let has_more = more || st.buffer.trimmed;
            tracing::debug!(
                target: log::SESS_LOAD,
                id = %self.id,
                tail = ?tail,
                bufferLen = st.buffer.len(),
                startIdx = start_idx,
                replayLen = events.len(),
                hasMoreAbove = has_more,
                priorSubscribers = st.subs.len(),
                "[sess-load] subscribe"
            );
            for ev in events {
                if !REPLAY_SKIP_TYPES.contains(&ev_type(&ev)) {
                    let _ = tx.send(ev);
                }
            }
            send_to(
                &tx,
                json!({"type": "replay_done", "hasMoreAbove": has_more}),
            );
            // Authoritative whenever the session has seen any to-do
            // activity (a finite cutoff): after a clear that's an explicit
            // `[]`, overriding the list a client rebuilt from replayed
            // tool uses the cutoff bounced server-side.
            let no_todos = Vec::new();
            let todos = st.latest_todos_at.is_finite().then(|| {
                (
                    st.latest_todos.as_ref().unwrap_or(&no_todos),
                    st.todos_stale,
                )
            });
            if let Some(snap) = build_session_snapshot(
                todos,
                st.latest_user_prompt.as_ref(),
                st.latest_init.as_ref(),
            ) {
                send_to(&tx, snap);
            }
            if let Some(ev) = st
                .first_commands
                .as_ref()
                .filter(|_| st.latest_init.is_none())
            {
                let _ = tx.send(ev.clone());
            }
            if st.has_query {
                let mut ready = self.ready_event(st);
                if let Some(p) = st.resumed_transcript_path() {
                    ready["transcriptPath"] = json!(p);
                }
                send_to(&tx, ready);
            }
            send_to(
                &tx,
                json!({"type": "mode_changed", "mode": st.permission_mode}),
            );
            if let Some(ev) = st.open_elsewhere_event() {
                send_to(&tx, ev);
            }
            // `this.model ?? this.sdkModel`, re-emitted when truthy: the raw
            // value a switch stored (`5`, `[]`), and none for `""` / `0`.
            let model = match st.model_value() {
                Value::Null => st.sdk_model.clone().map_or(Value::Null, Value::String),
                m => m,
            };
            if js::truthy(&model) {
                send_to(
                    &tx,
                    json!({"type": "model_changed", "model": model, "source": "sdk"}),
                );
            }
            if let Some(e) = &st.applied_effort {
                send_to(&tx, json!({"type": "effort_applied", "effort": e}));
            }
            send_to(&tx, st.turn_status());
            send_to(
                &tx,
                json!({"type": "usage_snapshot", "usage": st.usage_totals().to_json()}),
            );
            let mut tips_ev = json!({"type": "tips", "tips": st.tips});
            if let Some(sv) = &st.spinner_verbs {
                tips_ev["spinnerVerbs"] = sv.clone();
            }
            send_to(&tx, tips_ev);
            if let Some(c) = &st.last_cwd_broadcast {
                send_to(
                    &tx,
                    json!({"type": "cwd_changed", "cwd": c, "source": "resync"}),
                );
            }
            if st.goal.goal.is_some() {
                send_to(&tx, sessions_db::goal_event(&st.goal));
            }
            for ev in st.pending_prompt_events() {
                send_to(&tx, ev);
            }
            st.next_sub_id += 1;
            let id = st.next_sub_id;
            st.subs.push(Sub { id, tx: tx.clone() });
            if let Some(tab) = &tab_id {
                if st.holder_id.is_none() {
                    st.holder_id = Some(tab.clone());
                    st.announce_holder();
                } else {
                    send_to(
                        &tx,
                        json!({"type": "holder_changed", "holderId": st.holder_id}),
                    );
                }
            }
            for ev in post_sync {
                send_to(&tx, ev.clone());
            }
            (id, st.subs.len())
        });
        self.sub_count.send_replace(count);

        // sendFreshTitle / sendTaskSnapshot / sendQueueSnapshot.
        let me = self.arc();
        tokio::spawn(async move {
            me.send_fresh_title(sub_id, &tx);
            me.send_task_snapshot(sub_id, &tx);
            me.send_queue_snapshot(sub_id, &tx);
        });
        Subscription {
            session: self.arc(),
            id: sub_id,
            tab_id,
            rx,
        }
    }

    fn still_subscribed(&self, sub_id: u64) -> bool {
        self.with(|st| st.subs.iter().any(|s| s.id == sub_id))
    }

    /// Commit a start-up title load unless `title_seq` moved while it was
    /// loading (CC 2.1.348 — a rename made while `start()` was loading wins).
    fn apply_start_title(&self, seq: u64, title: String, resume: Option<&str>) {
        // CC 2.1.309 — the fresh branch also seeds the pending mirror.
        let mirror = session_titles::start_mirror(&title, resume);
        self.with(|st| {
            if st.title_seq != seq {
                return;
            }
            st.title = Some(title);
            if let Some(m) = mirror {
                st.pending_title_mirror = Some(m);
            }
        });
    }

    fn send_fresh_title(&self, sub_id: u64, tx: &EventTx) {
        // CC 2.1.348 — snapshot before the reads: a rename (or another
        // subscriber's lookup) that starts or lands while we look the title up
        // makes our answer stale.
        let seq = self.with(|st| st.title_seq);
        let next = session_titles::lookup_fresh_title(&self.cwd, &self.id);
        self.apply_fresh_title(seq, next, sub_id, tx);
    }

    fn apply_fresh_title(&self, seq: u64, next: Option<String>, sub_id: u64, tx: &EventTx) {
        let decision = self.with(|st| {
            let subscribed = st.subs.iter().any(|s| s.id == sub_id);
            if st.title_seq != seq {
                // CC 2.1.348 — a rename or concurrent lookup moved the title
                // while we were reading the old one — don't revert it. Just
                // echo the current name to this subscriber.
                let echo = subscribed
                    .then(|| {
                        st.title
                            .as_deref()
                            .filter(|t| !t.is_empty())
                            .map(str::to_owned)
                    })
                    .flatten();
                return (None, echo);
            }
            if let Some(n) = next
                && st.title.as_deref() != Some(n.as_str())
            {
                // Title moved (e.g. TUI rename arrived after start()).
                // Broadcast to every subscriber and persist into the index.
                // Bump the sequence so a slower concurrent lookup (another tab
                // subscribing) that read an older title can't land after this
                // one.
                st.title = Some(n.clone());
                st.title_seq += 1;
                st.broadcast(json!({"type": "session_title", "title": n}));
                return (Some((n, st.model.clone())), None);
            }
            let echo = subscribed
                .then(|| {
                    st.title
                        .as_deref()
                        .filter(|t| !t.is_empty())
                        .map(str::to_owned)
                })
                .flatten();
            (None, echo)
        });
        match decision {
            (Some((title, model)), _) => {
                let _ = sessions_db::upsert_session(
                    &self.id,
                    &self.cwd,
                    model.as_deref(),
                    Some(&title),
                );
            }
            (None, Some(title)) => {
                send_to(tx, json!({"type": "session_title", "title": title}));
            }
            (None, None) => {}
        }
    }

    /// `sendTaskSnapshot`: the persisted tasks (counters, status, subagent
    /// conversations), which a session rebuilt from disk can't replay from
    /// its buffer. Nothing stored: nothing sent.
    fn send_task_snapshot(&self, sub_id: u64, tx: &EventTx) {
        let tasks = session_tasks_db::list_session_tasks(&self.cwd, &self.id);
        if tasks.is_empty() || !self.still_subscribed(sub_id) {
            return;
        }
        let tasks: Vec<Value> = tasks.iter().map(TaskEntry::to_json).collect();
        send_to(tx, json!({"type": "task_snapshot", "tasks": tasks}));
    }

    fn load_queue_if_needed(&self) {
        if !self.with(|st| st.queue_loaded) {
            self.load_queue(&self.ordered());
        }
    }

    fn load_queue(&self, _: &Ordered) {
        if self.with(|st| st.queue_loaded) {
            return;
        }
        let rows = queue_db::list_queue(&self.cwd, &self.id);
        self.with(|st| {
            st.queue = rows;
            st.queue_loaded = true;
        });
    }

    /// `refreshQueueCache()`: a read that fails keeps the rows as they were.
    fn refresh_queue(&self, _: &Ordered) {
        let rows = queue_db::read_queue(&self.cwd, &self.id);
        self.with(|st| {
            if let Ok(rows) = rows {
                st.queue = rows;
            }
            st.queue_loaded = true;
        });
    }

    fn send_queue_snapshot(&self, sub_id: u64, tx: &EventTx) {
        self.load_queue_if_needed();
        // Sent under the lock: a newer `queue:updated` must not come first.
        self.with(|st| {
            if (!st.queue.is_empty() || st.sdk_queued_turns > 0.0)
                && st.subs.iter().any(|s| s.id == sub_id)
            {
                send_to(tx, st.queue_event(&self.id));
            }
        });
    }

    fn broadcast_queue(&self) {
        self.with(|st| {
            let ev = st.queue_event(&self.id);
            st.broadcast(ev);
        });
    }

    // ────────────────────────────── input ────────────────────────────────

    /// `sendInput(text, images?, opts?)`.
    pub fn send_input(&self, text: &str, images: &[ImageInput], opts: SendOptions) {
        let _ = self.send_input_value(&json!(text), input::image_values(images).as_ref(), opts);
    }

    /// `sendInput` with `text` and `images` as the route's body holds them.
    /// `Err` is the TypeError TS throws: after the turn was marked running,
    /// except for a slash command, which marks it after its breadcrumb.
    /// `Ok(false)` when the message wasn't taken: the session has ended, or
    /// another process owns it. TS drops it too, but there no session can end
    /// between a route's lookup and its send.
    pub fn send_input_value(
        &self,
        text: &Value,
        images: Option<&Value>,
        opts: SendOptions,
    ) -> Result<bool, String> {
        self.send_ordered(&self.ordered(), text, images, opts)
    }

    fn send_ordered(
        &self,
        _: &Ordered,
        text: &Value,
        images: Option<&Value>,
        opts: SendOptions,
    ) -> Result<bool, String> {
        // U23a: another process took the session over: its CLI owns the
        // transcript now, so nothing more goes to ours (it's being closed).
        if !self.with(|st| st.done) && self.claim_lost_to().is_some() {
            return Ok(false);
        }
        let uuid = input::uuid_or_new(opts.uuid.clone());
        // Files Claude wrote are read here, not under the chat's lock: one
        // may be large, or not answer.
        let checked = if opts.slash || !text.is_string() {
            Default::default()
        } else {
            let written = self.with(|st| st.post_write_snapshots.clone());
            crate::blocking::wait(|| written.check())
        };
        // The chat's bubble and the CLI's copy leave under one lock, so any
        // two sends keep one order. The channel is unbounded: a CLI that
        // doesn't read holds nothing up here.
        self.with(|st| -> Result<bool, String> {
            if st.done {
                return Ok(false);
            }
            let row = queue_db::QueuedRow {
                uuid: uuid.clone(),
                session_id: self.id.clone(),
                position: 0,
                text: text.clone(),
                images: images.and_then(Value::as_array).cloned(),
                slash: opts.slash,
                from_suggestion: false,
                from_goal: false,
                created_at_ms: now_ms(),
                held_by_stop: false,
                inline_pastes: opts.inline_pastes.clone(),
            };
            let mut input = recovery::TurnInput {
                row: row.clone(),
                inline_pastes: opts.inline_pastes.clone(),
                bash: vec![],
            };
            let was_mid_turn = st.turn_in_flight;
            if was_mid_turn {
                st.sent_mid_turn = true;
            } else {
                st.turn_is_theirs = true;
            }
            st.bus.mark_user_input();
            st.saw_user_input = true;
            // A slash command marks the turn running only after its
            // `slash_invoked` breadcrumb (below): the client arms the
            // failed-`/compact` notice when the breadcrumb finds no turn in
            // flight, and `turn_status` is buffered and replayed (U01t).
            if !opts.slash {
                st.turn_in_flight = true;
                st.broadcast_turn_status_if_changed();
            }
            // A recap of a conversation that's about to move would mislead.
            if let Some(recap) = st.recap_abort.take() {
                recap.cancel();
            }
            if opts.slash {
                let text = input::text_str(text, "trim")?;
                let (command, args) = input::slash_parts(text);
                st.broadcast(json!({"type": "sdk", "message": {
                    "type": "system", "subtype": "slash_invoked", "command": command, "args": args,
                    "session_id": self.id, "uuid": uuid,
                }}));
                st.turn_in_flight = true;
                st.broadcast_turn_status_if_changed();
                let _ = self.input_tx.send(ToCli::Message(json!({
                    "type": "user",
                    "message": {"role": "user", "content": text},
                    "parent_tool_use_id": null,
                    "session_id": self.id,
                    "uuid": uuid,
                })));
                st.untaken.push(untaken::Untaken {
                    row,
                    bash: vec![],
                    refused: false,
                });
                st.turn_inputs.push(input);
                return Ok(true);
            }
            let today = local_date_key();
            match &st.last_seen_local_date {
                None => st.last_seen_local_date = Some(today),
                Some(prev) if *prev != today => {
                    let now = chrono::Local::now().date_naive();
                    if let Some(b) = crate::reminders::date_change_reminder_body(prev, now) {
                        st.queue_reminder(&b);
                    }
                    st.last_seen_local_date = Some(today);
                }
                _ => {}
            }
            let text = input::text_str(text, "toLowerCase")?;
            if !st.ultrathink_disabled
                && let Some(b) = ultrathink_reminder_body(text, &opts.inline_pastes)
            {
                st.queue_reminder(b);
            }
            if was_mid_turn {
                st.queue_reminder(midturn_inject_reminder_body());
            }
            // `flushLinterModifiedReminder`: files rewritten since the
            // model's last write to them.
            if let Some(b) = st.post_write_snapshots.settle(checked) {
                st.queue_reminder(&b);
            }
            // The stale-TodoWrite nudge: every `STALE_TODO_TURN_THRESHOLD`
            // silent turns, and only about a list that exists.
            st.turns_since_todo_write += 1;
            if st.turns_since_todo_write >= todos::STALE_TODO_TURN_THRESHOLD {
                if let Some(list) = st.latest_todos.as_ref().filter(|l| !l.is_empty()) {
                    let body = todos::stale_todo_reminder_body(list);
                    st.queue_reminder(&body);
                }
                st.turns_since_todo_write = 0;
            }
            // Rearm the mid-turn counters for the coming turn.
            st.tool_uses_since_todo_touch = 0;
            st.fired_mid_turn_todo_reminder_this_turn = false;

            let (display_content, model_content) = match input::image_content(text, images)? {
                None => (json!(text), None),
                Some(blocks) => (Value::Array(blocks), Some(())),
            };
            st.broadcast(json!({"type": "sdk", "message": {
                "type": "user",
                "message": {"role": "user", "content": display_content},
                "parent_tool_use_id": null,
                "session_id": self.id,
                "uuid": uuid,
            }}));
            // `!` output first (past turns the user already saw), then the
            // goal and the reminders, closest to "now".
            let (bash, output) = st.take_bash_output();
            input.bash.clone_from(&bash);
            let prefix = format!("{output}{}{}", st.take_goal_reminder(), st.take_reminders());
            let content = match (model_content, prefix.is_empty()) {
                (None, true) => json!(text),
                (None, false) => json!(format!("{prefix}{text}")),
                (Some(()), true) => display_content,
                (Some(()), false) => {
                    let mut blocks = vec![json!({"type": "text", "text": prefix})];
                    blocks.extend(display_content.as_array().cloned().unwrap_or_default());
                    Value::Array(blocks)
                }
            };
            let mut msg = json!({
                "type": "user",
                "message": {"role": "user", "content": content},
                "parent_tool_use_id": null,
                "session_id": self.id,
                "uuid": uuid,
            });
            if opts.priority_now {
                msg["priority"] = json!("now");
                msg["origin"] = json!({"kind": "human"});
            }
            if !opts.inline_pastes.is_empty() {
                msg["inline_pastes"] = json!(opts.inline_pastes);
            }
            let _ = self.input_tx.send(ToCli::Message(msg));
            st.untaken.push(untaken::Untaken {
                row,
                bash,
                refused: false,
            });
            st.turn_inputs.push(input);
            Ok(true)
        })
    }

    /// What became of the message `uuid` if this chat has it already: its
    /// sender lost the answer and asks again (GF827). A message without an id
    /// of its own is always new.
    pub fn taken(&self, uuid: &Value) -> Option<Submitted> {
        let id = uuid.as_str().filter(|id| !id.is_empty())?;
        self.with(|st| {
            if st.queue.iter().any(|r| r.uuid == *uuid) {
                return Some(Submitted::Queued);
            }
            st.sent.has(id).then_some(Submitted::Sent)
        })
    }

    /// The `input` route's decision, in one step with what it decides: send
    /// the message now, or queue it (asked to, or in "wait" mode while Claude
    /// is busy or earlier messages wait). The server is the only one that
    /// knows. Rows held by a Stop don't count (CC 2.1.352): a message sent
    /// after Stop starts the next turn, and its success sends them after it.
    pub fn submit(&self, m: NewMessage) -> anyhow::Result<Submitted> {
        let order = self.ordered();
        self.load_queue(&order);
        if let Some(taken) = self.taken(&m.uuid) {
            return Ok(taken);
        }
        let queue = m.force_queue
            || self.with(|st| {
                let waits = || st.queue.iter().any(|r| !r.held_by_stop);
                st.recovering
                    || st.waits_for_restart()
                    || (!st.queue_dispatch_asap && (!st.is_idle_for_dispatch() || waits()))
            });
        if queue {
            self.enqueue_ordered(&order, m)?;
            return Ok(Submitted::Queued);
        }
        let opts = SendOptions {
            uuid: Some(m.uuid),
            slash: m.slash,
            priority_now: false,
            inline_pastes: m.inline_pastes,
        };
        let sent = self
            .send_ordered(&order, m.text, m.images, opts)
            .map_err(anyhow::Error::msg)?;
        Ok(if sent {
            Submitted::Sent
        } else {
            Submitted::NotTaken
        })
    }

    /// `enqueueMessage`: `text` and `uuid` of any JS type (S29a).
    pub fn enqueue_message(
        &self,
        text: &Value,
        images: Option<&Value>,
        uuid: Option<Value>,
        slash: bool,
        from_suggestion: bool,
        from_goal: bool,
    ) -> anyhow::Result<Value> {
        let uuid = input::uuid_or_new(uuid);
        let m = NewMessage {
            text,
            images,
            uuid: uuid.clone(),
            slash,
            from_suggestion,
            from_goal,
            force_queue: true,
            inline_pastes: vec![],
        };
        self.enqueue_ordered(&self.ordered(), m)?;
        Ok(uuid)
    }

    fn enqueue_ordered(&self, order: &Ordered, m: NewMessage) -> anyhow::Result<()> {
        self.load_queue(order);
        if !m.inline_pastes.is_empty() && !self.with(|st| st.ephemeral) {
            queue_db::keep_pastes(&self.cwd, &self.id, [(&m.uuid, &m.inline_pastes[..])]);
        }
        let mut row = queue_db::enqueue_tail(
            &self.cwd,
            NewQueued {
                session_id: &self.id,
                uuid: m.uuid,
                text: m.text.clone(),
                images: m.images,
                slash: m.slash,
                from_suggestion: m.from_suggestion,
                from_goal: m.from_goal,
            },
        )?;
        row.inline_pastes = m.inline_pastes;
        self.with(|st| st.queue.push(row));
        self.queue_changed();
        Ok(())
    }

    /// The database and the cache changed: tell the tabs.
    fn queue_changed(&self) {
        self.broadcast_queue();
        self.hand_queue_over();
    }

    /// Once this session has ended, tell the one that took its place about a
    /// change made behind its back: it may have read the queue already.
    /// Without one, the queue waits for the next `start()`.
    fn hand_queue_over(&self) {
        if !self.with(|st| st.done) {
            return;
        }
        let (mgr, me) = (self.manager(), self.arc());
        tokio::spawn(async move {
            if let Some(next) = mgr.bound(&me.id).await
                && !Arc::ptr_eq(&next, &me)
            {
                let order = next.ordered();
                next.refresh_queue(&order);
                next.broadcast_queue();
                next.flush_queue(&order, true);
            }
        });
    }

    /// A row popped for a send this session no longer took: back where it was.
    fn put_back_queued(&self, row: &queue_db::QueuedRow) {
        if let Err(e) = queue_db::put_back(&self.cwd, row) {
            tracing::error!(target: log::API, id = %self.id, "[queue] put back: {e}");
        }
        self.hand_queue_over();
    }

    pub fn remove_queued(&self, uuid: &str) -> anyhow::Result<bool> {
        let order = self.ordered();
        self.load_queue(&order);
        let ok = queue_db::remove_by_uuid(&self.cwd, &self.id, uuid)?;
        if ok {
            self.with(|st| st.queue.retain(|r| r.uuid != uuid));
            self.queue_changed();
        }
        Ok(ok)
    }

    pub fn move_queued(&self, uuid: &str, up: bool) -> anyhow::Result<bool> {
        let order = self.ordered();
        self.load_queue(&order);
        let ok = queue_db::move_by_uuid(&self.cwd, &self.id, uuid, up)?;
        if ok {
            self.refresh_queue(&order);
            self.queue_changed();
        }
        Ok(ok)
    }

    /// `sendQueuedNow`: `uuid` as a queue snapshot holds it (S29a).
    pub fn send_queued_now(&self, uuid: &Value, priority_now: bool) -> anyhow::Result<bool> {
        self.send_queued(&self.ordered(), uuid, priority_now)
    }

    /// The `queue/send-all` route: every queued message in order, with nothing
    /// else sent or queued in between. They join the running turn up to the
    /// first slash command, which always runs as its own turn: it and what
    /// follows go without priority, so the order stays. The uuids sent.
    pub fn send_all_queued(&self) -> anyhow::Result<Vec<Value>> {
        let order = self.ordered();
        self.load_queue(&order);
        let rows: Vec<(Value, bool)> =
            self.with(|st| st.queue.iter().map(|r| (r.uuid.clone(), r.slash)).collect());
        let mut sent = vec![];
        let mut join_running_turn = true;
        for (uuid, slash) in rows {
            join_running_turn &= !slash;
            if self.send_queued(&order, &uuid, join_running_turn)? {
                sent.push(uuid);
            }
        }
        Ok(sent)
    }

    fn send_queued(
        &self,
        order: &Ordered,
        uuid: &Value,
        priority_now: bool,
    ) -> anyhow::Result<bool> {
        // CC 2.1.311 — `send_input` drops input once the CLI has ended, so a
        // dead session leaves the row queued for its restart to drain.
        if self.with(|st| st.done) {
            return Ok(false);
        }
        self.load_queue(order);
        let Some(row) = queue_db::pop_by_uuid(&self.cwd, &self.id, uuid)? else {
            return Ok(false);
        };
        self.send_popped(order, row, priority_now)
            .map_err(anyhow::Error::msg)
    }

    /// Send a row that was just popped; back in the queue when the session no
    /// longer takes it.
    fn send_popped(
        &self,
        order: &Ordered,
        mut row: queue_db::QueuedRow,
        priority_now: bool,
    ) -> Result<bool, String> {
        row.inline_pastes = queue_db::pastes_of(&self.cwd, &row);
        self.with(|st| st.queue.retain(|r| r.uuid != row.uuid));
        self.broadcast_queue();
        let sent = self.send_ordered(
            order,
            &row.text,
            row.images.clone().map(Value::Array).as_ref(),
            SendOptions {
                uuid: Some(row.uuid.clone()),
                slash: row.slash,
                priority_now,
                inline_pastes: row.inline_pastes.clone(),
            },
        )?;
        if !sent {
            self.put_back_queued(&row);
            return Ok(false);
        }
        if !row.inline_pastes.is_empty() {
            queue_db::keep_pastes(&self.cwd, &self.id, []);
        }
        if let Some(u) = self.state().untaken.last_mut() {
            // Taken back, it's the row it was.
            u.row = row;
        }
        Ok(true)
    }

    pub fn queue_length(&self) -> usize {
        self.load_queue_if_needed();
        self.with(|st| st.queue.len())
    }

    pub fn queue_snapshot(&self) -> Vec<Value> {
        self.load_queue_if_needed();
        self.with(|st| st.queue.iter().map(QueuedRow::meta).collect())
    }

    fn spawn_flush_queue(&self) {
        let me = self.arc();
        // CC 2.1.352 — honour Stop holds on prompt-resolve drains too.
        tokio::spawn(async move { me.flush_queue_if_idle(true) });
    }

    /// `drainQueueOnStart`: the drain at the end of `start()`, which leaves
    /// a head held by a Stop (`unlessHeld`, CC 2.1.316).
    fn spawn_drain_queue_on_start(&self) {
        let me = self.arc();
        tokio::spawn(async move { me.flush_queue_if_idle(true) });
    }

    /// `drainQueueAfterSuccess`: a successful turn ends any Stop hold
    /// ([`Self::release_queue_holds`]), then drains as a Session that was
    /// never replaced does.
    ///
    /// Rust only (GF676): a turn that wasn't `theirs`, the user's, leaves the
    /// holds alone, and with `more` of their messages in the CLI the queue
    /// waits for the turn those get. Should none come, it goes on after
    /// [`NEXT_TURN`].
    fn spawn_drain_queue_after_success(&self, theirs: bool, more: bool) {
        let me = self.arc();
        tokio::spawn(async move {
            {
                let order = me.ordered();
                if theirs {
                    me.release_queue_holds(&order);
                }
                if !more {
                    // Releasing them may have failed (GF66).
                    return me.flush_queue(&order, true);
                }
            }
            tokio::time::sleep(NEXT_TURN).await;
            me.flush_queue_if_idle(true);
        });
    }

    /// `releaseQueueHolds` (CC 2.1.316): clear the Stop hold on this
    /// session's queue, only right before the success drain. The cache
    /// mirrors the DB's flag, so nothing is written when nothing is held,
    /// and a failed write leaves the cache held like the DB.
    fn release_queue_holds(&self, order: &Ordered) {
        self.load_queue(order);
        if !self.with(|st| st.queue.iter().any(|r| r.held_by_stop)) {
            return;
        }
        if queue_db::release_holds(&self.cwd, &self.id).is_err() {
            return;
        }
        self.with(|st| st.queue.iter_mut().for_each(|r| r.held_by_stop = false));
    }

    /// `reseedReadPathsAfterCompact` (B2.3): replay every file Claude has read
    /// whole through `seed_read_state(path, mtime)`, with its time at the
    /// read: the CLI skips one that changed since, which then needs a new
    /// read. The TS sends the time of now, and every path it was asked to
    /// read (GF820). Best effort per path.
    async fn reseed_read_paths_after_compact(&self) {
        // An index walk over the live set: a path Read mid-pass is still
        // visited, as iterating a JS `Set` would.
        let mut i = 0;
        while let Some((path, mtime)) = self.with(|st| st.read_times.get(i)) {
            i += 1;
            if let Some(h) = self.handle() {
                let _ = h.seed_read_state(&path, mtime).await;
            }
        }
    }

    /// `flushQueueIfIdle(opts)`. `unless_held` is `opts.unlessHeld`, the
    /// `start()` drain's (CC 2.1.316): what a Stop holds stays queued.
    pub fn flush_queue_if_idle(&self, unless_held: bool) {
        self.flush_queue(&self.ordered(), unless_held);
    }

    /// Where the TS skips a drain that meets another (`isDraining`), the
    /// second one waits here and looks again.
    fn flush_queue(&self, order: &Ordered, unless_held: bool) {
        // CC 2.1.318: a session under thinking-replay recovery is about to be
        // rebuilt with the failed prompt re-sent; the queue waits for the
        // rebuilt session.
        if self.with(|st| st.done || st.recovering || !st.is_idle_for_dispatch()) {
            return;
        }
        self.load_queue(order);
        if self.with(|st| st.queue.is_empty() || !st.is_idle_for_dispatch()) {
            return;
        }
        // The restarted CLI sends it (GF1033).
        if self.with(|st| st.waits_for_restart()) {
            if self.with(|st| !unless_held || st.queue.iter().any(|r| !r.held_by_stop)) {
                let (mgr, id) = (self.manager(), self.id.clone());
                tokio::spawn(async move { mgr.for_send(&id, false).await.map(drop) });
            }
            return;
        }
        // The TS stops at a held head. What was queued after the Stop goes
        // past it here: nothing else would send it, and with it waiting every
        // new message would queue too (GF676).
        let free = |st: &mut State| {
            let row = st.queue.iter().find(|r| !r.held_by_stop);
            row.map(|r| r.uuid.clone())
        };
        let next = if unless_held {
            let Some(uuid) = self.with(free) else {
                return;
            };
            queue_db::pop_by_uuid(&self.cwd, &self.id, &uuid)
        } else {
            queue_db::pop_head(&self.cwd, &self.id, false)
        };
        let Ok(Some(head)) = next else {
            return;
        };
        if let Err(e) = self.send_popped(order, head, false) {
            tracing::warn!(target: log::API, id = %self.id, "[queue] flushQueueIfIdle: {e}");
        }
    }

    // ─────────────────────────── permissions ─────────────────────────────

    /// The cap in force for a kind of call.
    fn tool_budget_cap(&self, kind: usize) -> Option<f64> {
        let limits = *self
            .tool_budget_limits
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let env = std::env::var_os(prompt_events::BUDGET_ENV[kind]);
        prompt_events::resolve_cap(
            limits[kind],
            env.as_deref().map(|e| e.to_string_lossy()).as_deref(),
        )
    }

    /// Counts a call of `tool` under `key`, or says why it may not run. The
    /// TS counts only what Claude asks for, so a limit doesn't hold where it
    /// needn't ask (GF819).
    fn over_tool_budget(&self, tool: &str, key: String) -> Option<String> {
        let kind = prompt_events::budget_kind(tool)?;
        let cap = self.tool_budget_cap(kind);
        self.with(|st| {
            let used = &mut st.tool_budget_used[kind];
            let denied = prompt_events::budget_denial(kind, cap, used.len() as u64);
            if denied.is_none() {
                used.insert(key);
            }
            denied
        })
    }

    /// The same chat goes on in `self`, and its limits with it.
    pub(crate) fn keep_tool_budget(&self, old: &Session) {
        let used = old.with(|st| st.tool_budget_used.clone());
        self.with(|st| st.tool_budget_used = used);
    }

    async fn can_use_tool(
        &self,
        tool_name: &str,
        input: Value,
        ctx: ToolPermissionContext,
    ) -> PermissionResult {
        // Counted by the hook, or here, for a CLI without its `onFailure`.
        let call = prompt_events::tool_use_id(&ctx.raw);
        let call = call.and_then(|id| id.as_str().map(str::to_owned));
        let counted = |id: &String| self.with(|st| st.has_counted(id));
        let key = match call.filter(counted) {
            Some(id) => id,
            None => {
                let key = uuid::Uuid::new_v4().to_string();
                if let Some(msg) = self.over_tool_budget(tool_name, key.clone()) {
                    return PermissionResult::deny(msg).host_decided();
                }
                key
            }
        };
        let answer = self.ask_permission(tool_name, input, ctx).await;
        if matches!(answer, PermissionResult::Deny { .. }) {
            self.with(|st| st.uncount_call(&key));
        }
        answer
    }

    async fn ask_permission(
        &self,
        tool_name: &str,
        input: Value,
        ctx: ToolPermissionContext,
    ) -> PermissionResult {
        let request_id = uuid::Uuid::new_v4().to_string();
        if is_goal_tool(tool_name, ctx.mcp_server.as_ref()) {
            return PermissionResult::allow(input).host_decided();
        }

        // CC 2.1.309: a dangerous rm/rmdir safety check in Bypass
        // permissions mode is denied at once with a rewrite hint instead of
        // parking a card, so an unattended session keeps going. Decided on
        // the session's mode: `ctx` doesn't carry a subagent's own.
        if let Some(msg) = crate::dangerous_rm_deny::bypass_dangerous_rm_denial(
            &self.permission_mode(),
            ctx.decision_reason.as_deref(),
            ctx.decision_reason_type.as_deref(),
            ctx.matched_ask_rule.is_some(),
        ) {
            return PermissionResult::deny(msg).host_decided();
        }

        // The request's own `tool_use_id`, any type; `None` drops the key.
        let tool_use_id = prompt_events::tool_use_id(&ctx.raw);
        let (tx, rx) = oneshot::channel::<PermissionResult>();
        #[derive(Clone, Copy, PartialEq)]
        enum Kind {
            Plan,
            Ask,
            Perm,
        }
        let questions = if tool_name == "AskUserQuestion" {
            events::parse_ask_questions(&input)
        } else {
            vec![]
        };
        let kind = if tool_name == "ExitPlanMode" {
            Kind::Plan
        } else if !questions.is_empty() {
            Kind::Ask
        } else {
            Kind::Perm
        };
        // CC 2.1.310 — show where a symlinked file leads. The engine
        // resolves it for its own terminal card but doesn't forward it
        // through `canUseTool`, so resolve it here before the card goes out.
        // Only the file tools pay the hop; everything else parks as before.
        // Aborted during the lookup: settle here rather than park a card
        // nobody can answer.
        let symlink = if kind == Kind::Perm
            && crate::permission_symlink::permission_file_path(tool_name, &input).is_some()
        {
            let (tool, inp, cwd) = (tool_name.to_owned(), input.clone(), self.cwd.clone());
            let dirs = self.opts.additional_directories.clone().unwrap_or_default();
            let found = tokio::task::spawn_blocking(move || {
                crate::permission_symlink::resolve_permission_symlink(&tool, &inp, &cwd, &dirs)
            })
            .await
            .unwrap_or(None);
            if ctx.cancel.is_cancelled() {
                return PermissionResult::deny("Aborted");
            }
            found
        } else {
            None
        };
        self.with(|st| {
            match kind {
                Kind::Plan => {
                    let plan = prompt_events::plan_text(&input);
                    let agent_id = js::prop(Some(&ctx.raw), "agent_id")
                        .filter(|a| js::truthy(a))
                        .cloned();
                    let ev = prompt_events::plan_event(
                        &request_id,
                        tool_use_id.as_ref(),
                        &plan,
                        Some(&input),
                        agent_id.as_ref(),
                    );
                    st.pending_plans.insert(
                        request_id.clone(),
                        PendingPlan {
                            tx,
                            tool_use_id,
                            plan,
                            raw: input,
                            agent_id,
                        },
                    );
                    st.broadcast(ev);
                }
                Kind::Ask => {
                    let ev =
                        prompt_events::ask_event(&request_id, tool_use_id.as_ref(), &questions);
                    st.pending_asks.insert(
                        request_id.clone(),
                        PendingAsk {
                            tx,
                            tool_use_id,
                            questions,
                        },
                    );
                    st.broadcast(ev);
                }
                Kind::Perm => {
                    let mut meta = prompt_events::permission_event(
                        &request_id,
                        tool_name,
                        &ctx.raw,
                        prompt_events::PermissionEventExtras {
                            mcp_server: ctx.mcp_server.clone(),
                            hook_ask: crate::hook_ask::hook_ask(
                                ctx.decision_reason.as_deref(),
                                ctx.decision_reason_type.as_deref(),
                            ),
                            safety_reason: crate::hook_ask::safety_ask_reason(
                                ctx.decision_reason.as_deref(),
                                ctx.decision_reason_type.as_deref(),
                            )
                            .or_else(|| crate::hook_ask::other_ask_reason(&ctx)),
                            worktree_removal: crate::hook_ask::worktree_removal_ask(
                                tool_name,
                                &input,
                                ctx.decision_reason.as_deref(),
                                ctx.decision_reason_type.as_deref(),
                            ),
                            managed_rules_only: st.managed_rules_only,
                        },
                    );
                    if let Some(s) = &symlink {
                        meta["symlink"] = s.to_json();
                    }
                    st.pending_permissions.insert(
                        request_id.clone(),
                        PendingPermission {
                            tx,
                            meta: meta.clone(),
                            input: input.clone(),
                            tool_name: tool_name.to_owned(),
                            suggestions: ctx.suggestions.clone(),
                        },
                    );
                    st.broadcast(meta);
                }
            }
            st.broadcast_turn_status_if_changed();
        });

        tokio::select! {
            r = rx => r.unwrap_or_else(|_| PermissionResult::deny("Aborted")),
            _ = ctx.cancel.cancelled() => {
                self.with(|st| {
                    let removed = match kind {
                        Kind::Plan => st.pending_plans.shift_remove(&request_id).map(|_| "plan"),
                        Kind::Ask => st.pending_asks.shift_remove(&request_id).map(|_| "ask"),
                        Kind::Perm => st.pending_permissions.shift_remove(&request_id).map(|_| "permission"),
                    };
                    if let Some(kind) = removed {
                        st.bus.mark_read(&request_id);
                        st.prompt_settled(kind, &request_id);
                        st.broadcast_turn_status_if_changed();
                    }
                });
                PermissionResult::deny("Aborted")
            }
        }
    }

    /// `resolvePermission(requestId, decision)`.
    pub fn resolve_permission(&self, request_id: &str, decision: PermissionDecision) -> bool {
        let mut flush = true;
        let ok = self.with(|st| {
            let Some(p) = st.pending_permissions.shift_remove(request_id) else { return false };
            st.bus.mark_read(request_id);
            st.prompt_settled("permission", request_id);
            if let PermissionDecision::Deny { message } = &decision {
                let non_blocking = p.meta.get("nonBlocking") == Some(&Value::Bool(true));
                if !non_blocking {
                    st.user_rejected_tool_use_ids.mark(p.meta.get("toolUseId"));
                }
                let _ = p.tx.send(PermissionResult::deny(
                    message.clone().unwrap_or_else(|| "User denied".into()),
                ));
                if non_blocking {
                    // CC 2.1.347 — Dismiss on the docked card: nothing is
                    // running, so broadcast the drop to idle.
                    st.broadcast_turn_status_if_changed();
                }
                // The turn goes on after any other one.
                flush = non_blocking;
                return true;
            }
            let input = if p.input.is_object() { p.input.clone() } else { json!({}) };
            // The card offers no standing grant for it (SDK 0.3.339).
            let once = p.meta.get("autoModeUnchecked").is_some_and(js::truthy);
            let destination = match &decision {
                _ if once => None,
                PermissionDecision::AllowAlwaysSession => Some("session".to_owned()),
                PermissionDecision::AllowAlwaysSave { destination } => Some(destination.clone()),
                _ => None,
            };
            let updated_permissions = destination.map(|dest| {
                let narrow = allow_rule_suggestions(p.suggestions.as_ref());
                let updates: Vec<Value> = if narrow.is_empty() {
                    vec![json!({"type": "addRules", "behavior": "allow", "rules": [{"toolName": p.tool_name}], "destination": dest})]
                } else {
                    narrow
                        .iter()
                        .map(|u| json!({"type": "addRules", "behavior": "allow", "rules": u["rules"], "destination": dest}))
                        .collect()
                };
                if dest == "projectSettings" {
                    let rules = updates.iter().filter_map(|u| u["rules"].as_array());
                    let rules: Vec<Value> = rules.flatten().cloned().collect();
                    crate::project_grants::note_rules(&self.cwd, &rules);
                }
                updates
            });
            let _ = p.tx.send(PermissionResult::Allow {
                updated_input: Some(input),
                updated_permissions,
                decision_classification: None,
            });
            st.broadcast_turn_status_if_changed();
            true
        });
        if ok && flush {
            self.spawn_flush_queue();
        }
        ok
    }

    /// `submitAskAnswer(requestId, answers)`.
    pub fn submit_ask_answer(&self, request_id: &str, answers: &[Value]) -> bool {
        let ok = self.with(|st| {
            let Some(p) = st.pending_asks.shift_remove(request_id) else {
                return false;
            };
            st.bus.mark_read(request_id);
            st.prompt_settled("ask", request_id);
            let result = if events::ask_answers_have_content(answers) {
                PermissionResult::allow(events::build_ask_updated_input(
                    &p.questions,
                    answers,
                    st.ask_unanswered_supported,
                ))
            } else {
                PermissionResult::deny("User cancelled the question")
            };
            let _ = p.tx.send(result);
            st.broadcast_turn_status_if_changed();
            true
        });
        if ok {
            self.spawn_flush_queue();
        }
        ok
    }

    /// `resolvePlan(requestId, decision)`.
    pub async fn resolve_plan(&self, request_id: &str, decision: PlanDecision) -> bool {
        let Some(p) = self.with(|st| st.pending_plans.shift_remove(request_id)) else {
            return false;
        };
        self.with(|st| {
            st.bus.mark_read(request_id);
            st.prompt_settled("plan", request_id);
        });
        match decision {
            PlanDecision::Reject { message } => {
                let deny = PermissionResult::deny(
                    message.unwrap_or_else(|| "User rejected the plan — keep iterating.".into()),
                );
                // TS broadcasts the status before the SDK writes the reply:
                // keep them together so the turn can't end in between.
                self.with(|st| {
                    // CC 2.1.323: a rejected plan is a rejection, not a failure.
                    st.user_rejected_tool_use_ids.mark(p.tool_use_id.as_ref());
                    let _ = p.tx.send(deny);
                    st.broadcast_turn_status_if_changed();
                });
                if p.agent_id.is_none() {
                    let mut patch = Map::new();
                    patch.insert("priorPlan".into(), json!(p.plan));
                    let _ = sessions_db::merge_session_state(&self.cwd, &self.id, patch);
                }
            }
            PlanDecision::Accept { edited_plan, mode } => {
                // CC 2.1.328 — "Accept & use auto mode": execute in `auto`
                // behind the same two gates `apply_permission_mode` applies
                // (`disableAutoMode` in user settings and `supportsAutoMode`
                // on the model's catalog row). Falls back to `acceptEdits`.
                let mut target_mode = "acceptEdits";
                if mode.as_deref() == Some("auto") && p.agent_id.is_none() {
                    let gate = settings::read_settings_js(Scope::User, &self.cwd)
                        .unwrap_or_else(|_| Some(Map::new()))
                        .map(Value::Object);
                    if !crate::auto_mode_disabled::is_auto_mode_disabled(gate.as_ref()) {
                        let unsupported = match self.effective_model().as_deref() {
                            Some(m) => self.model_catalog_info(m, None).await.is_some_and(|info| {
                                info.get("supportsAutoMode") == Some(&Value::Bool(false))
                            }),
                            None => false,
                        };
                        if !unsupported {
                            target_mode = "auto";
                        }
                    }
                }
                let raw = if p.raw.is_object() {
                    p.raw.clone()
                } else {
                    json!({})
                };
                let edited = edited_plan
                    .as_deref()
                    .map(js::trim)
                    .filter(|e| !e.is_empty());
                let mut updated_input = raw.clone();
                if let Some(e) = edited
                    && e != js::trim(&p.plan)
                {
                    updated_input["plan"] = json!(e);
                }
                if p.agent_id.is_some() {
                    self.with(|st| {
                        let _ = p.tx.send(PermissionResult::allow(updated_input));
                        st.broadcast_turn_status_if_changed();
                    });
                    self.spawn_flush_queue();
                    return true;
                }
                // CC 2.1.317 — the plan's target mode is recorded in the same
                // merge as `priorPlan`, so a reap before the next prompt
                // doesn't revive the session in plan from the transcript's
                // last stamp.
                let mut patch = Map::new();
                patch.insert(
                    "priorPlan".into(),
                    json!(edited.map(str::to_owned).unwrap_or_else(|| p.plan.clone())),
                );
                let record = permission_mode_record(target_mode, crate::now_ms(), true);
                patch.extend(record.clone());
                let unsaved = self.with(|st| {
                    // `permissionModeSeq++` with the merge under one lock: a
                    // switch awaiting the engine meanwhile then skips its
                    // own record (TS runs both in one tick).
                    st.permission_mode_seq += 1;
                    let saved = sessions_db::merge_session_state(&self.cwd, &self.id, patch);
                    st.permission_mode = target_mode.into();
                    st.permission_mode_picked = true;
                    st.planning = false;
                    st.plan_awaiting_verify = true;
                    let _ = p.tx.send(PermissionResult::Allow {
                        updated_input: Some(updated_input),
                        updated_permissions: Some(vec![
                            json!({"type": "setMode", "mode": target_mode, "destination": "session"}),
                        ]),
                        decision_classification: None,
                    });
                    st.broadcast(json!({"type": "mode_changed", "mode": target_mode}));
                    st.broadcast_turn_status_if_changed();
                    saved.err()
                });
                if let Some(e) = unsaved {
                    self.save_mode_later(record, &e);
                }
            }
        }
        self.spawn_flush_queue();
        true
    }

    async fn on_elicitation(&self, req: ElicitationRequest) -> Value {
        let request_id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel::<Value>();
        let meta = prompt_events::elicitation_event(&request_id, &req.raw);
        self.with(|st| {
            st.pending_elicitations.insert(
                request_id.clone(),
                PendingElicitation {
                    tx,
                    meta: meta.clone(),
                },
            );
            st.broadcast(meta);
            st.broadcast_turn_status_if_changed();
        });
        tokio::select! {
            r = rx => r.unwrap_or_else(|_| json!({"action": "cancel"})),
            _ = req.cancel.cancelled() => {
                self.with(|st| {
                    if st.pending_elicitations.shift_remove(&request_id).is_some() {
                        st.bus.mark_read(&request_id);
                        st.prompt_settled("elicitation", &request_id);
                        st.broadcast_turn_status_if_changed();
                    }
                });
                json!({"action": "cancel"})
            }
        }
    }

    /// `resolveElicitation(requestId, decision)`.
    pub fn resolve_elicitation(
        &self,
        request_id: &str,
        action: &str,
        content: Option<Value>,
    ) -> bool {
        let ok = self.with(|st| {
            let Some(p) = st.pending_elicitations.shift_remove(request_id) else {
                return false;
            };
            st.bus.mark_read(request_id);
            let result = if action == "accept" {
                let mut r = json!({"action": "accept"});
                if let Some(c) = content.filter(|c| !c.is_null()) {
                    r["content"] = c;
                }
                r
            } else {
                json!({"action": action})
            };
            let _ = p.tx.send(result);
            st.prompt_settled("elicitation", request_id);
            st.broadcast_turn_status_if_changed();
            true
        });
        if ok {
            self.spawn_flush_queue();
        }
        ok
    }

    // ───────────────────────── mode / model / misc ────────────────────────

    /// `interrupt()` → still-queued uuids from the CLI's receipt.
    ///
    /// CC 2.1.316: a Stop on a working turn marks what's queued behind it as
    /// held, so a replacement Session's `start()` drain (dead-process
    /// restart, account switch, idle revival, server restart) leaves it. The
    /// hold lasts until a turn here succeeds, or the user sends a held row
    /// (Send now / send-all). The status is read before any await, and a DB
    /// failure never stops the interrupt.
    pub async fn interrupt(&self) -> Vec<String> {
        self.interrupt_with(false).await.still_queued
    }

    /// `interrupt({ userStop })` (CC 2.1.346): when `user_stop` is true (the
    /// Stop button's route ONLY), sends `cancel_loop_wakeups: true` and cancels
    /// live self-paced wake-ups + broadcasts `loop_wakeups_cancelled` when the
    /// CLI reports `cancelled_loop_wakeups > 0`.
    pub async fn interrupt_with(&self, user_stop: bool) -> InterruptResult {
        let Some(h) = self.handle() else {
            return InterruptResult::default();
        };
        // Taken before any await: only wake-ups armed up to the Stop are ended.
        let stop_at = crate::now_ms();
        // An idle session's Stop waits for nothing.
        if self.with(|st| st.status() != TurnStatus::Idle) {
            let _order = self.ordered();
            self.with(|st| st.stopped = st.turn_in_flight);
            if queue_db::hold_all(&self.cwd, &self.id).is_ok() {
                let non_empty = self.with(|st| {
                    st.untaken
                        .iter_mut()
                        .for_each(|u| u.row.held_by_stop = true);
                    st.queue.iter_mut().for_each(|r| r.held_by_stop = true);
                    !st.queue.is_empty()
                });
                // CC 2.1.352 — let the queue strip say the rows are held.
                if non_empty {
                    self.broadcast_queue();
                }
            }
        }
        // `query.interrupt(userStop ? {cancelLoopWakeups: true} : undefined)`:
        // the SDK's receipt is `undefined` unless the reply's `still_queued`
        // is an array (SDK 0.3.352).
        let opts = claudius_agent::InterruptOptions {
            cancel_loop_wakeups: user_stop,
            ..Default::default()
        };
        let (tx, sent) = oneshot::channel();
        let _ = self.input_tx.send(ToCli::Interrupt(opts.clone(), tx));
        let sent = match sent.await {
            Ok(sent) => sent,
            // The pump is gone, and no message comes before this.
            Err(_) => h.send_interrupt(&opts).await,
        };
        let receipt = match sent {
            Ok(sent) => h.interrupt_receipt(sent).await.ok().flatten(),
            Err(_) => None,
        };
        let still_queued = receipt
            .as_ref()
            .map(|r| r.still_queued.clone())
            .unwrap_or_default();
        let cancelled_loop_wakeups = if user_stop {
            crate::session_loops::read_cancelled_loop_wakeups(
                receipt
                    .as_ref()
                    .map(claudius_agent::InterruptReceipt::to_json)
                    .as_ref(),
            )
        } else {
            0
        };
        if cancelled_loop_wakeups > 0 {
            self.with(|st| {
                st.loops.cancel_wakeups_up_to(stop_at);
                st.broadcast(json!({
                    "type": "loop_wakeups_cancelled",
                    "at": stop_at,
                    "count": cancelled_loop_wakeups,
                }));
            });
        }
        InterruptResult {
            still_queued,
            cancelled_loop_wakeups,
        }
    }

    async fn model_catalog_info(&self, model: &str, models: Option<&Value>) -> Option<Value> {
        // `!model` / `findModelInfo`'s `!id`: an empty id has no row.
        if model.is_empty() {
            return None;
        }
        let fetched;
        let models = match models {
            Some(m) => m,
            None => {
                let h = self.handle()?;
                fetched =
                    tokio::time::timeout(std::time::Duration::from_secs(3), h.supported_models())
                        .await
                        .ok()?
                        .ok()?;
                &fetched
            }
        };
        models
            .as_array()?
            .iter()
            .find(|m| {
                m.get("value").and_then(Value::as_str) == Some(model)
                    || m.get("resolvedModel").and_then(Value::as_str) == Some(model)
            })
            .cloned()
    }

    /// `leaveAutoIfModelUnsupported` → display name when auto was turned off.
    /// None when the engine refused to leave auto (CC 2.1.314): the session
    /// is still in auto, so there is no "auto mode is off" to announce.
    ///
    /// `inside_mode_switch` (`{insideModeSwitch: true}`): called by a running
    /// switch, [`Session::apply_permission_mode`]'s re-check, which leaves
    /// auto straight away. Queueing behind that switch, which waits on this
    /// call, would deadlock the chain.
    async fn leave_auto_if_model_unsupported(
        &self,
        model: Option<&str>,
        models: Option<&Value>,
        inside_mode_switch: bool,
    ) -> Option<String> {
        let model = model?;
        if self.permission_mode() != "auto" {
            return None;
        }
        let info = self.model_catalog_info(model, models).await;
        if info.as_ref().and_then(|i| i.get("supportsAutoMode")) != Some(&Value::Bool(false)) {
            return None;
        }
        let refused = if inside_mode_switch {
            self.apply_permission_mode_boxed("default".into(), true)
                .await
                .refused
                .is_some()
        } else {
            matches!(
                self.try_set_permission_mode("default", true).await,
                Ok(switched) if switched.refused.is_some()
            )
        };
        if refused {
            return None;
        }
        Some(
            info.and_then(|i| {
                i.get("displayName")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| model.to_owned()),
        )
    }

    /// `setPermissionMode(mode, {skipAutoExitReminder})`, ignoring what
    /// [`Session::try_set_permission_mode`] returns.
    pub async fn set_permission_mode(&self, mode: &str, skip_auto_exit_reminder: bool) {
        let _ = self
            .try_set_permission_mode(mode, skip_auto_exit_reminder)
            .await;
    }

    /// `setPermissionMode(mode, {skipAutoExitReminder})`: the mode in use
    /// once the switch settled, and the engine's refusal if it refused it.
    ///
    /// CC 2.1.314 runs switches one at a time (`permissionModeChain`), so
    /// each one's rollback target is a mode the engine already answered
    /// for: two quick refused switches could otherwise roll back onto the
    /// first, also-refused pick. The switch takes its place in the chain
    /// when this is called (not when the future is first polled), and runs
    /// on its own task, so a caller that goes away (an HTTP client hanging
    /// up) can't stop it halfway, as a TS promise can't be. Each one starts
    /// once the one before it settled, however that ended.
    ///
    /// `Err` is a throw out of `applyPermissionMode`, which TS's routes turn
    /// into a 500. Nothing in it throws any more (SDK 0.3.312's auto gate
    /// reads a `null` settings file as "not disabled"), so today it is only
    /// a switch the runtime dropped while shutting down.
    pub fn try_set_permission_mode(
        &self,
        mode: &str,
        skip_auto_exit_reminder: bool,
    ) -> impl std::future::Future<Output = Result<SetPermissionModeResult, String>> + Send + 'static
    {
        self.try_set_permission_mode_opts(mode, skip_auto_exit_reminder, false)
    }

    /// `setPermissionMode(mode, { skipAutoExitReminder, userPicked })`:
    /// CC 2.1.352 — `user_picked` is true only for the mode selector route.
    pub fn try_set_permission_mode_opts(
        &self,
        mode: &str,
        skip_auto_exit_reminder: bool,
        user_picked: bool,
    ) -> impl std::future::Future<Output = Result<SetPermissionModeResult, String>> + Send + 'static
    {
        let (settled, next) = oneshot::channel::<()>();
        let previous = self
            .permission_mode_chain
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(next);
        let me = self.arc();
        let mode = mode.to_owned();
        let run = tokio::spawn(async move {
            if let Some(previous) = previous {
                // Sent or dropped: either way that switch is over.
                let _ = previous.await;
            }
            let result = me
                .apply_permission_mode(mode, skip_auto_exit_reminder, user_picked)
                .await;
            drop(settled);
            result
        });
        async move {
            match run.await {
                Ok(result) => Ok(result),
                Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
                Err(e) => Err(e.to_string()),
            }
        }
    }

    /// [`Session::apply_permission_mode`] behind a named future type: it and
    /// [`Session::leave_auto_if_model_unsupported`] await each other, and
    /// without one the compiler can't tell their futures are `Send`.
    fn apply_permission_mode_boxed(
        &self,
        mode: String,
        skip_auto_exit_reminder: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SetPermissionModeResult> + Send + '_>>
    {
        Box::pin(self.apply_permission_mode(mode, skip_auto_exit_reminder, false))
    }

    /// `applyPermissionMode`: one switch, its turn in the chain come.
    async fn apply_permission_mode(
        &self,
        mut mode: String,
        skip_auto_exit_reminder: bool,
        user_picked: bool,
    ) -> SetPermissionModeResult {
        if self.opts.restricted_mode == Some(true) && mode == "bypassPermissions" {
            mode = "default".into();
        }
        if mode == "auto" {
            // SDK 0.3.312 — `isAutoModeDisabled` reads both the top-level
            // and the `permissions.` spelling, and reports `false` for a
            // `null` file instead of throwing on its property read.
            let gate = settings::read_settings_js(Scope::User, &self.cwd)
                .unwrap_or_else(|_| Some(Map::new()))
                .map(Value::Object);
            if crate::auto_mode_disabled::is_auto_mode_disabled(gate.as_ref()) {
                mode = "default".into();
            }
        }
        // CC 2.1.299: a model without auto mode can't go (back) into auto.
        // The model checked is kept: one a `set_model` puts in place during
        // the awaits below is re-checked at the end.
        let mut auto_checked: Option<String> = None;
        if mode == "auto" {
            auto_checked = self.effective_model();
            if let Some(m) = auto_checked.as_deref()
                && let Some(info) = self.model_catalog_info(m, None).await
                && info.get("supportsAutoMode") == Some(&Value::Bool(false))
            {
                mode = "default".into();
            }
        }
        let (was_plan, was_auto, prev, seq) = self.with(|st| {
            let was = (st.permission_mode == "plan", st.permission_mode == "auto");
            st.permission_mode_seq += 1;
            let prev = std::mem::replace(&mut st.permission_mode, mode.clone());
            (was.0, was.1, prev, st.permission_mode_seq)
        });
        // CC 2.1.314 — the engine answers a refused `set_permission_mode`
        // with an error control response. Roll back and report it, so every
        // tab's pill ends on the mode in use. A dead or closing session
        // can't answer at all ("Query closed before response received"):
        // that isn't a refusal, so the pick is kept for the restart.
        let mut substituted_from: Option<String> = None;
        if let Some(h) = self.handle() {
            match h.set_permission_mode(&mode).await {
                Ok(answer) => {
                    self.with(|st| st.planning = false);
                    // SDK 0.3.332: resolves with the mode now in effect, which
                    // is not always the mode asked for (one of the SDK's
                    // `PermissionMode`s, `"manual"` read as `"default"`).
                    if let Some(effective) = answer.as_deref().filter(|e| *e != mode.as_str()) {
                        let updated = self.with(|st| {
                            if st.permission_mode_seq == seq {
                                st.permission_mode = effective.to_owned();
                                true
                            } else {
                                false
                            }
                        });
                        if updated {
                            substituted_from = Some(mode);
                            mode = effective.to_owned();
                        }
                    }
                }
                Err(e) => {
                    let reason = e.to_string();
                    if !self.is_dead()
                        && !self.with(|st| st.done)
                        && !is_transport_closed_error(&reason)
                    {
                        // Only undo our own write: plan acceptance may have written
                        // the mode during the await. The check, the rollback and its
                        // broadcast under one lock, so it can't land in between.
                        let current = self.with(|st| {
                            if st.permission_mode_seq == seq {
                                st.permission_mode = prev.clone();
                                st.broadcast(json!({"type": "mode_changed", "mode": prev}));
                            }
                            st.permission_mode.clone()
                        });
                        return SetPermissionModeResult {
                            mode: current,
                            refused: Some(PermissionModeRefusal {
                                requested: mode,
                                reason,
                            }),
                            substituted: None,
                        };
                    }
                }
            }
        }
        // Reminders only once the engine took the switch: a refused switch
        // didn't leave plan or auto.
        if !was_plan && mode == "plan" {
            let state = sessions_db::get_session_state(&self.cwd, &self.id);
            if let Some(prior) = state
                .get("priorPlan")
                .and_then(Value::as_str)
                .map(js::trim)
                .filter(|s| !s.is_empty())
            {
                self.with(|st| st.queue_reminder(&plan_mode_reentry_reminder_body(prior)));
            }
        }
        if was_auto && mode != "auto" && !skip_auto_exit_reminder {
            self.with(|st| st.queue_reminder(auto_mode_exit_reminder_body()));
        }
        self.broadcast(json!({"type": "mode_changed", "mode": mode}));
        // CC 2.1.317 — record the switch so a reap or restart before the
        // next prompt still knows it (`resume_permission_mode`). Only here,
        // once the engine took it (a refusal returned above), and not when
        // plan acceptance wrote the mode during the await: `resolve_plan`
        // recorded its own `acceptEdits`, which is the mode in use. A save
        // that fails is tried again later. The check and the write under one
        // lock, so plan acceptance can't land between them.
        let record = permission_mode_record(&mode, crate::now_ms(), user_picked);
        let unsaved = self.with(|st| {
            if st.permission_mode_seq != seq {
                return None;
            }
            st.permission_mode_picked = user_picked;
            sessions_db::merge_session_state(&self.cwd, &self.id, record.clone()).err()
        });
        if let Some(e) = unsaved {
            self.save_mode_later(record, &e);
        }
        // A `set_model` that landed during the awaits above ran its auto
        // check while the mode wasn't `auto` yet, so nothing re-checked the
        // new model against the `auto` just written: do it now (after our
        // own `mode_changed`, so the `default` one broadcasts last). The
        // model the SDK resolved counts too, as at the check.
        if mode == "auto" {
            let model = self.effective_model();
            if model != auto_checked {
                self.leave_auto_if_model_unsupported(model.as_deref(), None, true)
                    .await;
            }
        }
        SetPermissionModeResult {
            mode: self.permission_mode(),
            refused: None,
            substituted: substituted_from.map(|requested| PermissionModeSubstitution { requested }),
        }
    }

    /// Tries again to save the mode in `record`, unless the chat has moved on
    /// to another or has a newer record, and says so in the chat when it
    /// can't.
    fn save_mode_later(&self, record: Map<String, Value>, why: &anyhow::Error) {
        tracing::warn!(target: log::API, id = %self.id, err = %why, "the permission mode wasn't saved");
        let Some(mine) = read_permission_mode_record(&record) else {
            return;
        };
        let weak = self.weak.clone();
        tokio::spawn(async move {
            let mut why = String::new();
            for wait in [200, 800, 3000] {
                tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                let Some(s) = weak.upgrade() else { return };
                // Under one lock, as the first save: a switch made meanwhile
                // keeps its own record.
                let saved = s.with(|st| {
                    if st.permission_mode != mine.mode {
                        return None;
                    }
                    let state = sessions_db::try_session_state(&s.cwd, &s.id);
                    Some(state.and_then(|state| {
                        if read_permission_mode_record(&state).is_some_and(|r| r.at > mine.at) {
                            return Ok(());
                        }
                        sessions_db::merge_session_state(&s.cwd, &s.id, record.clone())
                    }))
                });
                match saved {
                    None => why.clear(),
                    Some(Ok(())) => return,
                    Some(Err(e)) => why = e.to_string(),
                }
            }
            let Some(s) = weak.upgrade().filter(|_| !why.is_empty()) else {
                return;
            };
            s.broadcast(json!({
                "type": "sdk",
                "message": {
                    "type": "system",
                    "subtype": "informational",
                    "level": "warning",
                    "content": format!(
                        "This chat's permission mode couldn't be saved ({why}). It applies now; \
                         check it when you open the chat again."
                    ),
                    "uuid": uuid::Uuid::new_v4().to_string(),
                    "session_id": s.id,
                },
            }));
        });
    }

    /// `setModel(model, source)` with a string id (`None`: `undefined`, a
    /// reset): [`Session::set_model_value`].
    pub async fn set_model(
        &self,
        model: Option<String>,
        source: &str,
    ) -> Result<ModelSwitched, SetModelError> {
        self.set_model_value(model.map(Value::String), source).await
    }

    /// `setModel(model, source)` with `model` as the route got it (`body?.model
    /// ?? undefined`, U21c1a): any JSON value, `None` for `undefined`. TS never
    /// looks at its type, so it goes as it came to the engine's `set_model`
    /// request (`JSON.stringify` leaves out an `undefined` one), `this.model`,
    /// the sessions row (bound as better-sqlite3 binds it), the sticky user
    /// settings (`model || undefined`), the `model_changed` broadcast and the
    /// result. Only a string can match a catalog row (`findModelInfo` uses
    /// `===`), so the fast-mode diff and the auto check see none for any other
    /// value, and only a truthy value reaches the warning's settings merge.
    pub async fn set_model_value(
        &self,
        model: Option<Value>,
        source: &str,
    ) -> Result<ModelSwitched, SetModelError> {
        let previous = self.model_value();
        let mut transport_gone = false;
        if let Some(h) = self.handle() {
            let mut req = json!({"subtype": "set_model"});
            if let Some(m) = &model {
                req["model"] = m.clone();
            }
            if let Err(e) = h.request(req).await {
                let error = e.to_string();
                // CC 2.1.331 — a dead or closing process can't answer, which
                // isn't a refusal: keep the pick so the next restart uses it,
                // and skip the catalog fetch below.
                if !self.is_dead() && !self.with(|st| st.done) && !is_transport_closed_error(&error)
                {
                    return Err(SetModelError::Refused {
                        error,
                        model: previous,
                    });
                }
                transport_gone = true;
            }
        }
        // `this.model = model`; the text form follows the create's reading
        // (a falsy value reads `""`; no primitive form: none).
        let text = create_options::string_option(model.as_ref()).unwrap_or(None);
        let title = self.with(|st| {
            st.model = text;
            st.model_raw = model.clone().filter(|m| !m.is_string() && !m.is_null());
            st.title.clone()
        });
        let _ = sessions_db::upsert_session_value(
            &self.id,
            &self.cwd,
            model.as_ref(),
            title.as_deref(),
        );
        self.keep_model_pick(model.as_ref());
        let is_default_pick = model.as_ref().and_then(Value::as_str) == Some("default");
        // An ended CLI's list is still at hand (its `initialize` reply), and
        // the Default row needs it to keep the saved model.
        let mut models = self.persist_sticky_model(model.as_ref()).await;
        if transport_gone {
            models = None;
        } else if !is_default_pick {
            models = match self.handle() {
                Some(h) => h.supported_models().await.ok(),
                None => None,
            };
        }
        // `model && previousModel && model !== previousModel`, then each
        // looked up by `===`: two different non-empty strings.
        let id = model
            .as_ref()
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty());
        let mut fast: Option<bool> = None;
        if let (Some(ms), Some(m), Some(p)) =
            (&models, id, previous.as_str().filter(|p| !p.is_empty()))
            && m != p
        {
            let find = |id: &str| {
                ms.as_array().and_then(|a| {
                    a.iter()
                        .find(|x| {
                            x.get("value").and_then(Value::as_str) == Some(id)
                                || x.get("resolvedModel").and_then(Value::as_str) == Some(id)
                        })
                        .cloned()
                })
            };
            if let (Some(pi), Some(ni)) = (find(p), find(m)) {
                let f = |v: &Value| {
                    v.get("supportsFastMode")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                };
                if f(&pi) != f(&ni) {
                    fast = Some(f(&ni));
                }
            }
        }
        let off = match &models {
            Some(ms) => {
                // `model ?? this.sdkModel`: a non-string has no row.
                let target = match &model {
                    None => self.with(|st| st.sdk_model.clone()),
                    Some(Value::String(m)) => Some(m.clone()),
                    Some(_) => None,
                };
                self.leave_auto_if_model_unsupported(target.as_deref(), Some(ms), false)
                    .await
            }
            None => None,
        };
        // CC 2.1.316: a chat-command switch to an id the engine won't
        // recognize warns (`unrecognizedModelWarningFor`, same catalog as
        // above), with one id on both the broadcast and the reply so the
        // client shows it at most once. Its throw (a `null` settings file, a
        // malformed catalog row) rejects `setModel` before the broadcast.
        let warning = if source == "chat_command" {
            let env = match &self.opts.runtime.env_override {
                Some(env) => JsObject::from_env(env.clone()),
                None => JsObject::process_env(),
            };
            model_recognition::warning_for_cwd_value(
                &self.cwd,
                model.as_ref(),
                models.as_ref(),
                env,
            )
            .map_err(|e| SetModelError::Thrown(e.to_string()))?
        } else {
            None
        }
        .map(|text| UnrecognizedModelWarning {
            text,
            id: uuid::Uuid::new_v4().to_string(),
        });
        // TS's `model: undefined` (a reset to the default) is left out.
        let mut ev = json!({"type": "model_changed"});
        if let Some(m) = &model {
            ev["model"] = m.clone();
        }
        ev["source"] = json!(source);
        if let Some(f) = fast {
            ev["fastModeNowSupported"] = json!(f);
        }
        if let Some(o) = off {
            ev["autoModeOffFor"] = json!(o);
        }
        if let Some(w) = &warning {
            ev["unrecognizedModelWarning"] = json!(w.text);
            ev["unrecognizedModelWarningId"] = json!(w.id);
        }
        self.broadcast(ev);
        // Auto-disable the advisor on any model change: not every model pairs
        // with every advisor (fable rejects them with a 400). Clear the file
        // too — `applyFlagSettings({advisorModel: null})` falls back to it.
        if let Some(previous_advisor) = self.advisor_model().filter(|a| !a.is_empty()) {
            if let Err(e) = settings::clear_user_advisor_model(&self.cwd) {
                tracing::error!(target: log::SESSION, "[session.setModel] advisor settings write failed: {e}");
            }
            self.set_advisor_model(None).await;
            let mut ev = json!({
                "type": "advisor_disabled_on_model_change",
                "previousAdvisor": previous_advisor,
            });
            if let Some(m) = &model {
                ev["newModel"] = m.clone();
            }
            self.broadcast(ev);
        }
        Ok(ModelSwitched {
            model: model.unwrap_or(Value::Null),
            warning,
        })
    }

    /// `persistModelToUserSettings(model)`; the model list it read, which
    /// only a `"default"` pick needs.
    async fn persist_sticky_model(&self, model: Option<&Value>) -> Option<Value> {
        let models = match self.handle() {
            Some(h) if model.and_then(Value::as_str) == Some("default") => {
                h.supported_models().await.ok()
            }
            _ => None,
        };
        settings::persist_model_value_to_user_settings_with_catalog(
            &self.cwd,
            model,
            models.as_ref().and_then(Value::as_array).map(Vec::as_slice),
        );
        models
    }

    /// `setAdvisorModel` — mid-session apply via the flag-settings layer.
    /// `None` clears the override (the SDK then falls back to settings.json).
    pub async fn set_advisor_model(&self, model: Option<String>) {
        if !self.with(|st| st.has_query) {
            return;
        }
        if let Some(h) = self.handle() {
            let _ = h.apply_flag_settings(json!({"advisorModel": model})).await;
        }
        self.with(|st| st.advisor_model = model);
    }

    /// `enforceAdvisorModelCompatibility` — fable-class request models reject
    /// any advisor; idempotent no-op otherwise.
    async fn enforce_advisor_model_compatibility(&self, model: Option<&str>) {
        // `if (!this.advisorModel) return`: an empty advisor is no advisor.
        let Some(previous_advisor) = self.advisor_model().filter(|a| !a.is_empty()) else {
            return;
        };
        if !model.is_some_and(|m| m.contains("fable")) {
            return;
        }
        self.clear_incompatible_advisor(previous_advisor, json!(model))
            .await;
    }

    /// `rename(title)`: `Ok(Some(warning))` is `{ ok: true, warning }` (CC
    /// 2.1.319: renamed, but the transcript couldn't be updated).
    pub async fn rename(&self, title: &str) -> Result<Option<&'static str>, String> {
        let trimmed = js::trim(title).to_owned();
        if trimmed.is_empty() {
            return Err("title required".into());
        }
        sessions_db::set_session_title(&self.cwd, &self.id, &trimmed).map_err(|e| e.to_string())?;
        // CC 2.1.348 — the stored name changed: any title lookup already in
        // flight read the old one and must not apply it (see `title_seq`).
        self.with(|st| st.title_seq += 1);
        // CC 2.1.309 — tell the running engine too, the way an IDE host does
        // (`rename_session`, source "host", which the CLI counts as a user
        // rename). Without it the live process keeps its generated name, and
        // that is what other sessions see.
        let told_engine = self.rename_in_engine(&trimmed).await;
        let mut warning = None;
        match sessions_store::rename(&self.id, &trimmed, Some(&self.cwd)) {
            Ok(()) => self.with(|st| st.pending_title_mirror = None),
            Err(e) => {
                // CC 2.1.319 — a transcript that exists but couldn't be
                // written (EACCES, ENOSPC …) isn't the "no JSONL yet" case:
                // unless the engine took the name, the CLI and `--resume`
                // keep the old one, so say so.
                if !told_engine && !sessions_store::is_missing_transcript_error(&e.to_string()) {
                    warning = Some(sessions_store::RENAME_MAY_NOT_LAST_WARNING);
                }
                // Usually "no JSONL yet" for a session that hasn't completed
                // a turn. Unless the engine took the name (it then persists
                // it itself), remember it and re-mirror at the next turn
                // boundary.
                self.with(|st| {
                    st.pending_title_mirror = (!told_engine).then(|| trimmed.clone());
                });
            }
        }
        self.with(|st| {
            st.title = Some(trimmed.clone());
            st.title_seq += 1;
            st.broadcast(json!({"type": "session_title", "title": trimmed}));
        });
        Ok(warning)
    }

    /// `renameInEngine(title)`: the SDK's `rename_session` control request,
    /// best effort and bounded at 5 s so a wedged control channel can't hang
    /// the rename route. Whether the engine accepted it.
    async fn rename_in_engine(&self, title: &str) -> bool {
        let Some(h) = self.handle() else {
            return false;
        };
        let request = h.rename_session(title, Some(&self.id));
        matches!(
            tokio::time::timeout(std::time::Duration::from_secs(5), request).await,
            Ok(Ok(_))
        )
    }

    /// `flushPendingTitleMirror()`: a rename whose transcript write failed
    /// (made before the first turn flushed) is re-sent once a turn has
    /// completed, and retried at each turn boundary until it lands or the
    /// user renames again. A newer rename that landed while this append was
    /// in flight is re-asserted, because its own append may have been
    /// written first.
    async fn flush_pending_title_mirror(&self) {
        let Some(title) = self.with(|st| st.pending_title_mirror.clone()) else {
            return;
        };
        if sessions_store::rename(&self.id, &title, Some(&self.cwd)).is_err() {
            // Still no transcript (or a transient write error) — next turn.
            return;
        }
        let next = self.with(|st| {
            let next = session_titles::mirror_after_append(
                st.pending_title_mirror.as_deref(),
                &title,
                st.title.as_deref(),
            );
            if next == session_titles::MirrorAfterAppend::Cleared {
                st.pending_title_mirror = None;
            }
            next
        });
        if let session_titles::MirrorAfterAppend::Reassert(current) = next {
            let _ = sessions_store::rename(&self.id, &current, Some(&self.cwd));
        }
    }

    pub fn goal(&self) -> SessionGoal {
        self.with(|st| st.goal.clone())
    }

    pub fn set_goal(&self, goal: &str) -> anyhow::Result<SessionGoal> {
        let g = sessions_db::set_session_goal(&self.cwd, &self.id, goal)?;
        self.with(|st| {
            st.goal = g.clone();
            st.goal_announced = false;
            let ev = sessions_db::goal_event(&st.goal);
            st.broadcast(ev);
        });
        Ok(g)
    }

    /// `markGoalAchieved(summary, endedBy)`: end the current goal, invoked by
    /// the in-process `report_goal_achieved` tool. `Limit` (CC 2.1.354) when
    /// only the user-written limit in the goal ended it, so the banner
    /// doesn't celebrate. A goal that ended at its limit can still be
    /// upgraded to achieved; otherwise a no-op when there's no goal or it
    /// already ended (the model occasionally double-calls). Returns whether
    /// the goal changed, so the tool's reply to the model is truthful; a
    /// failed write is an error and leaves the goal as it was.
    pub fn mark_goal_achieved(
        &self,
        summary: &str,
        ended_by: sessions_db::GoalEndedBy,
    ) -> anyhow::Result<bool> {
        let (has_goal, achieved, prev) =
            self.with(|st| (st.goal.goal.is_some(), st.goal.achieved, st.goal.ended_by));
        if !has_goal {
            return Ok(false);
        }
        let upgrade = prev == Some(sessions_db::GoalEndedBy::Limit)
            && ended_by == sessions_db::GoalEndedBy::Achieved;
        if achieved && !upgrade {
            return Ok(false);
        }
        let g = sessions_db::set_goal_achieved(&self.cwd, &self.id, summary, ended_by)?;
        Ok(self.with(|st| {
            st.goal = g;
            let ev = sessions_db::goal_event(&st.goal);
            st.broadcast(ev);
            st.goal.achieved
        }))
    }

    pub fn clear_goal(&self) -> anyhow::Result<SessionGoal> {
        let g = sessions_db::clear_session_goal(&self.cwd, &self.id)?;
        self.with(|st| {
            st.goal = g.clone();
            st.goal_announced = true;
            let ev = sessions_db::goal_event(&st.goal);
            st.broadcast(ev);
        });
        Ok(g)
    }

    /// `claimHolder(tabId)`.
    pub fn claim_holder(&self, tab_id: &str) {
        self.with(|st| {
            st.holder_id = Some(tab_id.to_owned());
            st.announce_holder();
        });
    }

    /// U23a `lostClaim()`: the owner that took this session over, if one has
    /// (no re-read).
    pub fn lost_claim(&self) -> Option<crate::session_locks::SessionOwner> {
        self.lost_claim_to
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// U23a `claimLostTo()`: re-read the session lock through the manager
    /// that registered the session. `None` while this process still owns it;
    /// otherwise the new owner, and the session is being closed.
    pub fn claim_lost_to(&self) -> Option<crate::session_locks::SessionOwner> {
        if let Some(lost) = self.lost_claim() {
            return Some(lost);
        }
        self.manager
            .get()
            .and_then(Weak::upgrade)?
            .check_claim(self)
    }

    /// U23a `announceClaimLost(owner)`: tell every tab another process took
    /// this session over, once. The manager closes the session right after.
    pub fn announce_claim_lost(&self, owner: &crate::session_locks::SessionOwner) {
        {
            let mut lost = self
                .lost_claim_to
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if lost.is_some() {
                return;
            }
            *lost = Some(owner.clone());
        }
        self.broadcast(json!({"type": "claim_lost", "owner": owner.to_json()}));
    }

    /// `(asks, permissions, elicitations)` for `/pending-prompts`.
    pub fn pending_prompts(&self) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
        self.with(|st| {
            let asks = st
                .pending_asks
                .iter()
                .map(|(id, p)| prompt_events::ask_event(id, p.tool_use_id.as_ref(), &p.questions))
                .collect();
            let perms = st
                .pending_permissions
                .values()
                .map(|p| p.meta.clone())
                .collect();
            let elic = st
                .pending_elicitations
                .values()
                .map(|p| p.meta.clone())
                .collect();
            (asks, perms, elic)
        })
    }

    /// The plans waiting for an answer, as `plan_approval_request` sends them.
    pub fn pending_plans(&self) -> Vec<Value> {
        self.with(|st| {
            let all = st.pending_prompt_events().into_iter();
            all.filter(|e| events::ev_type(e) == "plan_approval_request")
                .collect()
        })
    }

    /// Whether the permission request `request_id` still waits for an answer.
    pub fn permission_is_pending(&self, request_id: &str) -> bool {
        self.with(|st| st.pending_permissions.contains_key(request_id))
    }

    pub async fn stop_task(&self, task_id: &str) -> Result<(), String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        h.stop_task(task_id).await.map_err(|e| e.to_string())
    }

    /// `backgroundTasks(toolUseId?)`: push in-flight foreground work to the
    /// background (Ctrl+B): that one blocking task, or all of them. `false`
    /// only when the given tool use matched no foreground task.
    pub async fn background_tasks(&self, tool_use_id: Option<&str>) -> Result<bool, String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        h.background_tasks(tool_use_id)
            .await
            .map_err(|e| e.to_string())
    }

    /// `rewindFiles(userMessageId, opts?)`: put the files the session edited
    /// back as they were at that user message (`enableFileCheckpointing` is
    /// always on), or with `dry_run: Some(true)` only report what would
    /// change. The CLI's `RewindFilesResult`: `canRewind: false` with an
    /// `error` (unknown message, no checkpoint) is an `Ok`, not a failure.
    /// `POST /:id/rewind` reads the query itself, like the TS route.
    pub async fn rewind_files(
        &self,
        user_message_id: &str,
        dry_run: Option<bool>,
    ) -> Result<Value, String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        h.rewind_files(user_message_id, dry_run)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn get_context_usage(&self, summary: bool) -> Result<Value, String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        h.get_context_usage(summary.then(|| json!({"detail": "summary"})))
            .await
            .map_err(|e| e.to_string())
    }

    /// `getWeeklyUsedSkills()`: the skills invoked in the last 7 days, for
    /// the full `/context` fetch. `None` (unknown, not unused) without a
    /// query or when the scan fails.
    pub async fn get_weekly_used_skills(&self) -> Option<Vec<String>> {
        let usage = self.fetch_full_usage()?.await.ok()?;
        Some(crate::usage_behaviors::extract_weekly_used_skills(&usage))
    }

    /// `getUsageBehaviors()`: the day/week behaviours behind the Cost
    /// overlay's warnings. `None` without a query, when the scan fails, or
    /// when the CLI has none (not a claude.ai subscriber).
    pub async fn get_usage_behaviors(&self) -> Option<Value> {
        let usage = self.fetch_full_usage()?.await.ok()?;
        crate::usage_behaviors::extract_usage_behaviors(&usage)
    }

    /// `fetchFullUsage()`: the usage call with the local-transcript
    /// behaviours scan (`skipBehaviors: false`), shared per query for
    /// `FULL_USAGE_TTL_MS`. The idle plan-usage poll doesn't use it.
    fn fetch_full_usage(&self) -> Option<crate::usage_behaviors::Scan> {
        let h = self.handle()?;
        let id = h.id();
        Some(self.full_usage.get(&id, move || async move {
            h.get_usage(false).await.map_err(|e| e.to_string())
        }))
    }

    // ── MCP controls: each user-initiated change queues the `mcp-delta`
    // reminder (crate::mcp_delta) for the next turn ──

    /// `mcpServerStatus()`: the CLI's per-server status list (`Null` when its
    /// reply has none: the SDK's `undefined`).
    pub async fn mcp_server_status(&self) -> Result<Value, String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        h.mcp_server_status().await.map_err(|e| e.to_string())
    }

    /// `mcpServerStatus()` as `GET /api/mcp` reads it: `Ok(None)` when the
    /// reply has no `mcpServers` (the SDK's `undefined`, so the route leaves
    /// `status` out), and a `null` reply fails as the SDK's
    /// `response.mcpServers` does.
    pub async fn mcp_server_status_reply(&self) -> Result<Option<Value>, String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        match h.request(json!({"subtype": "mcp_status"})).await {
            Ok(Value::Null) => Err("Cannot read properties of null (reading 'mcpServers')".into()),
            Ok(reply) => Ok(reply.get("mcpServers").cloned()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// `reconnectMcp(name)`. The server can still be `pending` when the CLI
    /// answers, so the reminder says it "may still be connecting" instead of
    /// re-querying its status.
    pub async fn reconnect_mcp(&self, name: &str) -> Result<(), String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        h.reconnect_mcp_server(name)
            .await
            .map_err(|e| e.to_string())?;
        self.queue_mcp_delta(crate::mcp_delta::McpDelta {
            reconnecting: vec![name.to_owned()],
            ..Default::default()
        });
        Ok(())
    }

    /// Starts a sign-in to an MCP server that wants one: the CLI's reply
    /// (`authUrl`, `requiresUserAction`, ..). Once the browser comes back,
    /// the CLI connects the server by itself.
    pub async fn sign_in_mcp(&self, name: &str) -> Result<Value, String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        h.mcp_authenticate(name).await.map_err(|e| e.to_string())
    }

    /// Ends that sign-in with the address the browser was sent to, for a
    /// browser that can't reach the CLI itself.
    pub async fn finish_mcp_sign_in(&self, name: &str, url: &str) -> Result<(), String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        h.mcp_submit_oauth_callback_url(name, url)
            .await
            .map_err(|e| e.to_string())
    }

    /// `toggleMcp(name, enabled)`: the reminder names the server available
    /// again, or disabled by the user.
    pub async fn toggle_mcp(&self, name: &str, enabled: bool) -> Result<(), String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        h.toggle_mcp_server(name, enabled)
            .await
            .map_err(|e| e.to_string())?;
        let names = vec![name.to_owned()];
        self.queue_mcp_delta(if enabled {
            crate::mcp_delta::McpDelta {
                added: names,
                ..Default::default()
            }
        } else {
            crate::mcp_delta::McpDelta {
                disabled: names,
                ..Default::default()
            }
        });
        Ok(())
    }

    /// `setMcpServers(servers)`: replace the session's SDK-added MCP servers
    /// (an empty set removes them all; file-configured servers are left
    /// alone). Returns the CLI's `{added, removed, errors}` report. The
    /// reminder names what was added, except servers that failed to
    /// connect, and what was removed.
    ///
    /// Since SDK 0.3.323 `mcp_set_servers` replaces every in-process server
    /// too, the spawn-time goal server included, so it's re-sent with the
    /// set (`withGoalMcpServer`: ours wins on a name clash and keeps the
    /// clashing entry's position, otherwise it goes last).
    pub async fn set_mcp_servers(
        &self,
        servers: impl IntoIterator<Item = (String, McpServerConfig)>,
    ) -> Result<Value, String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        let mut servers: IndexMap<String, McpServerConfig> = servers.into_iter().collect();
        servers.insert(
            GOAL_MCP_SERVER_NAME.into(),
            McpServerConfig::Sdk(Arc::new(self.goal_mcp_server())),
        );
        let data = h
            .set_mcp_servers(servers)
            .await
            .map_err(|e| e.to_string())?;
        self.queue_mcp_delta(crate::mcp_delta::set_servers_delta(&data));
        Ok(data)
    }

    /// `getPluginLoadErrors()`: the plugins the newest `system/init` said
    /// failed to load ([`crate::plugins::plugin_error_array`]).
    pub fn plugin_load_errors(&self) -> Vec<Value> {
        self.with(|st| st.plugin_load_errors.clone())
    }

    /// `reloadPlugins({holdOnCacheImpact})`: the CLI's `reload_plugins`
    /// reply, or why it failed (`no active query` without a CLI).
    pub async fn reload_plugins(&self, hold_on_cache_impact: bool) -> Result<Value, String> {
        let h = self.handle().ok_or_else(|| "no active query".to_owned())?;
        h.reload_plugins(hold_on_cache_impact)
            .await
            .map_err(|e| e.to_string())
    }

    /// `queueReminder(this, "mcp-delta", body)`, unless the delta is empty.
    fn queue_mcp_delta(&self, delta: crate::mcp_delta::McpDelta) {
        if let Some(body) = crate::mcp_delta::mcp_delta_reminder_body(&delta) {
            self.with(|st| st.queue_reminder(&body));
        }
    }

    /// `notifyMemoryUpdate(updates)`: queue the `memory-update` reminder,
    /// naming the changed paths this session has Read as stale.
    pub fn notify_memory_update(&self, updates: &[crate::auto_memory::MemoryUpdate]) {
        self.with(|st| {
            let body = crate::auto_memory::memory_update_reminder(updates, &st.recent_read_paths);
            if let Some(body) = body {
                st.queue_reminder(&body);
            }
        });
    }

    /// [`Self::resync_from_disk`], then the chat's status again: the tabs take
    /// an old reply for Claude at work (GF588).
    pub fn resync(&self) {
        if self.resync_from_disk() > 0 {
            self.with(|st| {
                let ev = st.turn_status();
                st.fan_out(&Arc::new(ev));
            });
        }
    }

    /// `resyncFromDisk()` — append transcript entries this chat hasn't sent
    /// (e.g. turns written by another client of the same session file). The
    /// TS sends again what its buffer no longer holds (GF556).
    pub fn resync_from_disk(&self) -> usize {
        self.jsonl_resync_busy.store(true, Ordering::SeqCst);
        let _busy = ClearOnDrop(&self.jsonl_resync_busy);
        let log_empty = || {
            let buffer_len = self.with(|st| st.buffer.len());
            tracing::debug!(target: log::SESS_LOAD, id = %self.id, cwd = %self.cwd, bufferLen = buffer_len, "[sess-load] resyncFromDisk empty");
        };
        let Some(file) = sessions_store::transcript_file(&self.id, Some(&self.cwd)) else {
            log_empty();
            return 0;
        };
        // What this chat never sent, each with the time it is sent under: its
        // own, else 1 ms after the message before it.
        let read = crate::transcript_cache::live(&file, false, |disk| {
            let (mut picked, mut times) = (Vec::new(), Vec::new());
            let mut carried: Option<i64> = None;
            self.with(|st| {
                // Older than all a trimmed buffer holds: a tab pages it, and
                // sent now it would stand after newer ones.
                let oldest = st.buffer.trimmed.then(|| st.oldest_message_at());
                let oldest = oldest.flatten();
                for i in 0..disk.len() {
                    carried = disk.at(i).or(carried.map(|c| c + 1));
                    if st.sent.has(disk.uuid(i)) {
                        continue;
                    }
                    if carried.zip(oldest).is_some_and(|(at, oldest)| at < oldest) {
                        st.sent.add(disk.uuid(i));
                        continue;
                    }
                    picked.push(i);
                    times.push(carried);
                }
            });
            Ok((disk.len(), disk.build_named(&picked)?, times))
        });
        let (disk_len, missing, times) = match read {
            Ok(read) => read,
            Err(e) => {
                tracing::debug!(target: log::SESS_LOAD, id = %self.id, err = %e, "[sess-load] resyncFromDisk FAILED");
                return 0;
            }
        };
        if disk_len == 0 {
            log_empty();
            return 0;
        }
        // CC 2.1.330 — read fork lineage once before acquiring the state lock
        // and running the seen-set/broadcast loop, so broadcasts never yield
        // mid-replay and live events can't interleave with replayed history.
        let forked = if missing.is_empty() {
            Arc::default()
        } else {
            self.read_fork_lineage(&self.id, &file)
        };
        let own = if missing.is_empty() {
            String::new()
        } else {
            self.own_entrypoint()
        };
        self.with(|st| {
            // Looked at again: the CLI may have sent some meanwhile.
            let mut added = 0;
            // Read, not done by our CLI: the calls don't count as its, and the
            // user's ticks stay, but for what was changed after them (GF590).
            let todos = st.latest_todos.clone();
            let since = st.latest_todos_at;
            st.is_replaying = true;
            for ((m, by), at) in missing.into_iter().zip(times) {
                let known = m.get("uuid").and_then(Value::as_str);
                if known.is_none_or(|uuid| st.sent.has(uuid)) {
                    continue;
                }
                let m = crate::fork_lineage::with_forked_from(m, &forked);
                st.replays_news = at.is_some_and(|a| a as f64 >= since);
                st.note_outside(&m, at, by.as_deref(), &own);
                st.track_scheduled_loops(&m, at, true);
                let mut ev = json!({"type": "sdk", "message": m});
                if let Some(a) = at {
                    ev["at"] = json!(a);
                }
                st.broadcast(ev);
                added += 1;
            }
            st.is_replaying = false;
            st.replays_news = false;
            st.apply_manual_todo_overrides();
            // The tabs took the lists they were sent as they stood there.
            if added > 0 && (st.latest_todos != todos || !st.manual_todo_overrides.is_empty()) {
                st.broadcast_todos();
            }
            tracing::debug!(
                target: log::SESS_LOAD,
                id = %self.id,
                diskLen = disk_len,
                added,
                bufferLen = st.buffer.len(),
                "[sess-load] resyncFromDisk done"
            );
            added
        })
    }

    /// `getScheduledLoops`: the loops and wake-ups the agent armed (with
    /// `CronCreate` / `ScheduleWakeup`) in this session's lifetime.
    /// A terminal's are `inherited`: they run in another process.
    pub fn scheduled_loops(&self) -> Vec<crate::session_loops::SessionLoop> {
        self.with(|st| {
            let mut loops = st.loops.loops();
            for mut l in st.loops_elsewhere.loops() {
                if !loops.iter().any(|ours| ours.id == l.id) {
                    l.inherited = true;
                    loops.push(l);
                }
            }
            loops
        })
    }

    /// `hasArmedLoops(now)`: a loop that still needs this session's CLI (the
    /// reaper keeps the session). Evaluated outside the state lock: a
    /// one-shot cron's first fire runs the cron iterator.
    pub fn has_armed_loops(&self, now: i64) -> bool {
        // CC 2.1.311 — a dead CLI took the loop timers with it, so an ended
        // session has nothing to keep alive; without this the reaper re-armed
        // forever and pinned the dead session in memory.
        if self.with(|st| st.done) {
            return false;
        }
        crate::loop_keepalive::has_armed_loop(&self.with(|st| st.loops.loops()), now)
    }

    /// `hasLiveBackgroundAgents()` (CC 2.1.319): a backgrounded agent,
    /// workflow or teammate is still running, so the reaper keeps the session.
    /// Shells, monitors, MCP tasks and ambient tasks don't count, nor does an
    /// agent silent for
    /// [`BACKGROUND_AGENT_KEEPALIVE_MS`](crate::background_agent_keepalive::BACKGROUND_AGENT_KEEPALIVE_MS).
    pub fn has_live_background_agents(&self) -> bool {
        self.with(|st| st.has_live_background_agents(st.task_now()))
    }

    /// Pins the clock `has_live_background_agents` reads and task events are
    /// stamped with.
    #[cfg(test)]
    pub(crate) fn set_task_clock(&self, clock: fn() -> i64) {
        self.with(|st| st.task_clock = Some(clock));
    }

    /// `isDead()` (CC 2.1.311): the CLI ended on its own (a crash, a non-zero
    /// exit, a stream error) rather than through [`Session::end`], which the
    /// reaper, a rebuild and a delete all call first. [`Session::send_input`]
    /// drops every message once `done`, so a dead session silently swallows
    /// them until
    /// [`SessionManager::restart_if_dead`](crate::session_manager::SessionManager::restart_if_dead)
    /// rebuilds it.
    pub fn is_dead(&self) -> bool {
        self.with(|st| st.done && (st.died_on_its_own || !self.abort.is_cancelled()))
    }

    /// The last start found no folder to run in, so no CLI was tried.
    pub(crate) fn folder_failed(&self) -> bool {
        self.with(|st| st.folder_failed)
    }

    /// `cameUpLive()`: this instance's CLI sent a live `system/init`, so it
    /// did come up. Passive callers of `restart_if_dead` (a stream connect, a
    /// poller) only restart such a session — the "crashed between turns"
    /// case; one that dies on boot would only die again, while the rebuild
    /// unbinds the id and swaps the instance under its open tabs.
    pub fn came_up_live(&self) -> bool {
        self.with(|st| st.saw_live_init)
    }

    /// `closeStreams()`: drop every open subscriber so its SSE stream ends
    /// and the tab's `EventSource` reconnects — the session has been rebuilt
    /// under the same id, so the stream route resolves the new one and
    /// replays into it.
    ///
    /// TS closes only the streams the stream route registered an `onClose`
    /// for; Rust has one subscriber kind, so every subscription ends (the
    /// holder slot is released as each is dropped).
    pub fn close_streams(&self) {
        let count = self.with(|st| {
            st.subs.clear();
            st.subs.len()
        });
        self.sub_count.send_replace(count);
    }

    /// This session was closed for a new one that didn't start. Its tabs say
    /// so, then connect again, which tries once more.
    pub(crate) fn replace_failed(&self, error: &crate::session_manager::CreateError) {
        if !matches!(error, crate::session_manager::CreateError::Removed) {
            let message = if self.with(|st| st.recovering) {
                format!("Auto-recovery failed: {error}")
            } else {
                format!("The chat couldn't be started again: {error}")
            };
            self.broadcast(json!({"type": "error", "message": message}));
        }
        self.close_streams();
    }

    /// `requestRecap(origin)`: generate the "where were we?" recap and
    /// broadcast it as `session_recap`, or a `session_recap_error` with the
    /// reason it was skipped (`running`, `rate_limited`, `disabled`,
    /// `no_history`, `failed`). A recap cancelled by a new turn or a newer
    /// recap broadcasts nothing.
    pub async fn request_recap(&self, origin: &str) {
        let error = |reason: &str| json!({"type": "session_recap_error", "reason": reason});
        if self.status() == TurnStatus::Running {
            self.broadcast(error("running"));
            return;
        }
        let now = now_ms();
        if self.with(|st| {
            st.last_recap_at
                .is_some_and(|at| now - at < session_recap::RECAP_DEDUPE_WINDOW_MS)
        }) {
            self.broadcast(error("rate_limited"));
            return;
        }
        // `settings.sessionRecapEnabled` throws on a `null` file: the route
        // logs the rejection and nothing is broadcast.
        let user_settings = settings::read_settings_js(Scope::User, &self.cwd);
        let Some(user_settings) = user_settings.unwrap_or_else(|_| Some(Map::new())) else {
            let msg = settings::null_property_error("sessionRecapEnabled");
            tracing::warn!("[api/sessions/recap] requestRecap failed: {msg}");
            return;
        };
        if user_settings.get("sessionRecapEnabled") == Some(&Value::Bool(false)) {
            self.broadcast(error("disabled"));
            return;
        }
        // TS throws here (an `sdk` event without a message): the route logs
        // the rejection and nothing is broadcast.
        let Some((tail, turns)) =
            self.with(|st| session_recap::extract_transcript_tail(&st.buffer))
        else {
            tracing::warn!("[api/sessions/recap] requestRecap failed: an sdk event has no message");
            return;
        };
        // TS also checks `!tail.trim()`: a counted turn always leaves a
        // prefixed line, so `turns == 0` is the whole condition.
        if turns == 0 {
            self.broadcast(error("no_history"));
            return;
        }
        // Claim the dedupe slot before the query, and supersede an older
        // recap.
        let token = CancellationToken::new();
        self.with(|st| {
            st.last_recap_at = Some(now);
            if let Some(old) = st.recap_abort.replace(token.clone()) {
                old.cancel();
            }
        });
        let input = session_recap::RecapInput {
            cwd: self.cwd.clone(),
            transcript_tail: tail,
            model: self.model(),
            env: self
                .with(|st| st.account_env.clone())
                .or_else(|| self.opts.runtime.env_override.clone()),
            claude_bin: self.opts.runtime.claude_bin.clone(),
        };
        let outcome = session_recap::generate_recap(input, token.clone()).await;
        if token.is_cancelled() {
            return;
        }
        match outcome {
            session_recap::RecapOutcome::Ok(text) => self.broadcast(json!({
                "type": "session_recap", "text": text, "at": now_ms(), "origin": origin,
            })),
            session_recap::RecapOutcome::Aborted => {}
            session_recap::RecapOutcome::EmptyResponse => self.broadcast(json!({
                "type": "session_recap_error", "reason": "failed", "message": "empty response",
            })),
            session_recap::RecapOutcome::Failed(message) => self.broadcast(json!({
                "type": "session_recap_error", "reason": "failed", "message": message,
            })),
        }
    }

    /// `runBashCommand`: run a `!` command on the session's persistent shell.
    /// The result is broadcast as a synthetic user message (the chat's
    /// BashIO row; the model isn't invoked) and queued for the next prompt.
    /// `uuid` is the body's, any JSON value (`?? randomUUID()` already
    /// applied). `Err` is what the TS code throws (a non-string uuid with a
    /// sudo password): the route's empty 500. The password is never logged,
    /// broadcast or queued: the block carries the command as typed.
    pub async fn run_bash_command(
        &self,
        command: &str,
        sudo_password: Option<&str>,
        uuid: Value,
    ) -> Result<BashRun, &'static str> {
        let bash = crate::bash_mode::get_or_create_bash_session(
            &self.id,
            &self.cwd,
            self.with(|st| st.bash_folder.clone()),
        );
        let result = match crate::bash_mode::plan_bash_command(command, sudo_password, &uuid)? {
            crate::bash_mode::BashPlan::CompoundSudo => crate::bash_mode::BashExecResult {
                stdout: String::new(),
                stderr: crate::bash_mode::COMPOUND_SUDO_ERROR.to_owned(),
                exit_code: -1,
                truncated: false,
                timed_out: false,
            },
            crate::bash_mode::BashPlan::Run(wrapped) => {
                let r = bash.exec(&wrapped, crate::bash_mode::DEFAULT_TIMEOUT).await;
                let clean = |t| crate::bash_mode::without_password(t, sudo_password);
                crate::bash_mode::BashExecResult {
                    stdout: clean(r.stdout),
                    stderr: clean(r.stderr),
                    ..r
                }
            }
        };
        self.keep_bash_folder(bash.folder());
        let block = crate::bash_mode::format_bash_io_block(command, &result.stdout, &result.stderr);
        let output = untaken::BashOutput {
            uuid: uuid.clone(),
            block,
            at: now_ms(),
        };
        self.with(|st| {
            st.broadcast(output.event(&self.id));
            st.bash_output.push(output);
            st.save_bash_output();
        });
        // CC 2.1.337 / 2.1.354 — the returned stdout/stderr are the chat
        // echo's and the model's text (ANSI stripped, NULs as newlines), so
        // inline Run-button output matches them.
        let result = crate::bash_mode::BashExecResult {
            stdout: crate::bash_mode::clean_bash_output(&result.stdout),
            stderr: crate::bash_mode::clean_bash_output(&result.stderr),
            ..result
        };
        Ok(BashRun { uuid, result })
    }

    /// The `!` shell is in `folder` now.
    fn keep_bash_folder(&self, folder: Option<String>) {
        let folder = folder.filter(|f| *f != self.cwd);
        self.with(|st| {
            if st.bash_folder == folder {
                return;
            }
            st.bash_folder = folder;
            if !st.ephemeral {
                let patch = Map::from_iter([(BASH_FOLDER_KEY.to_owned(), json!(st.bash_folder))]);
                let _ = sessions_db::merge_session_state(&self.cwd, &self.id, patch);
            }
        });
    }

    /// `end()` — close input, abort the CLI, settle every open prompt. In two
    /// steps, which the manager takes apart: [`Self::mark_ended`] stops the
    /// session accepting anything, [`Self::finish_end`] waits for its CLI.
    pub async fn end(&self) {
        self.mark_ended(EndIf::Always);
        self.finish_end().await;
    }

    /// `end()` up to where nothing more gets in: a message or a subscriber
    /// comes either before this or finds the session ended. Takes only the
    /// state lock. False when `when` doesn't hold, and then nothing changes.
    fn mark_ended(&self, when: EndIf) -> bool {
        let st = self.state();
        Ending { session: self, st }.mark(when)
    }

    /// The rest of `end()`, once [`Self::mark_ended`] went ahead.
    pub(crate) async fn finish_end(&self) {
        self.stop_jsonl_watcher();
        // Ephemeral loop state goes too (a stale handle reads no ghosts).
        self.with(|st| {
            st.drain_pending_decisions("Aborted");
            st.loops.clear();
            st.loops_elsewhere.clear();
        });
        crate::transcript_cache::forget(&self.id);
        // The `!` shell and its process group go with the session.
        crate::bash_mode::drop_bash_session(&self.id);
        if let Some(h) = self.handle() {
            h.close().await;
            // Unlike the TS backend (a long-lived Node process reaps the child
            // later), the Rust server may be about to exit, and the next CLI
            // on this transcript must not start while this one can write it:
            // wait for the exit itself. The close bounds it: SIGTERM after
            // 2 s and SIGKILL 5 s later, or in a shutdown (`begin_exit`)
            // SIGTERM at once and SIGKILL 2 s later.
            h.wait_exit().await;
            // Before the chat's next process starts and reads the queue.
            self.keep_untaken_now();
        }
    }
}

/// `resolveSpinnerVerbsSetting(cwd, userValue)` (CC 2.1.332): the merged
/// settings' `spinnerVerbs`, as the SDK's `resolveSettings` merges it over
/// user, project, local and managed: the strongest `mode`, and every scope's
/// `verbs`, the weakest first, each once.
pub fn resolve_spinner_verbs_setting(cwd: &str, user_value: Option<&Value>) -> Option<Value> {
    let of = |m: Map<String, Value>| m.get("spinnerVerbs").cloned();
    let read = |scope| settings::read_settings_js(scope, cwd).ok().flatten();
    let scopes = [
        user_value.cloned(),
        read(Scope::Project).and_then(of),
        read(Scope::Local).and_then(of),
        crate::managed_settings::resolve_managed_raw().and_then(of),
    ];
    let mut merged: Option<Value> = None;
    for v in scopes.into_iter().flatten().filter(|v| !v.is_null()) {
        if let Some(whole) = crate::managed_settings::merge_value(merged.as_mut(), v, false) {
            merged = Some(whole);
        }
    }
    merged
}

/// What [`Session::run_bash_command`] returns: the uuid it broadcast under
/// and the shell's result.
#[derive(Debug)]
pub struct BashRun {
    pub uuid: Value,
    pub result: crate::bash_mode::BashExecResult,
}

/// Clears a flag when dropped: the `finally { busy = false }`.
struct ClearOnDrop<'a>(&'a AtomicBool);

impl Drop for ClearOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// `validateWorkspaceCwd(cwd)`; a folder that doesn't answer within
/// [`folder::ANSWER`] is one that can't be read.
async fn validate_workspace_cwd(cwd: &str) -> Result<(), String> {
    let p = std::path::Path::new(cwd);
    if !p.is_absolute() {
        return Err(format!(
            "Workspace path `{cwd}` isn't an absolute folder path. Fix the path or re-add the workspace using its full path."
        ));
    }
    match folder::ask_async(p.to_owned(), folder::ANSWER).await {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(format!(
            "Workspace path `{cwd}` exists but isn't a directory. Pick a different folder for this workspace."
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!(
            "Workspace folder `{cwd}` doesn't exist. The folder was moved or deleted — recreate it, or remove this workspace from the sidebar and re-add the real path."
        )),
        Err(e) => Err(unreadable_folder(cwd, &e)),
    }
}

fn unreadable_folder(cwd: &str, e: &std::io::Error) -> String {
    format!(
        "Can't read workspace folder `{cwd}` ({}). Fix the path or pick a different folder.",
        e.raw_os_error().map(errno_name).unwrap_or("unknown error")
    )
}

/// Node's `err.code`: libuv's name, `UNKNOWN` when it has none.
#[cfg(unix)]
fn errno_name(code: i32) -> &'static str {
    claudius_agent::binary::errno_name(code).unwrap_or("UNKNOWN")
}

#[cfg(not(unix))]
fn errno_name(code: i32) -> &'static str {
    match code {
        13 => "EACCES",
        1 => "EPERM",
        20 => "ENOTDIR",
        40 | 62 => "ELOOP",
        10060 => "ETIMEDOUT",
        _ => "unknown error",
    }
}

/// `goalSystemPromptAppend`: the system-prompt section for the goal that
/// exists at session start. An ended goal (achieved, or stopped by its own
/// limit) isn't put back in front of the model on restart / resume.
fn goal_system_prompt_append(goal: &SessionGoal) -> String {
    let Some(g) = goal.goal.as_ref().filter(|_| !goal.achieved) else {
        return String::new();
    };
    [
        "## Session goal",
        "",
        "The user has set an explicit goal for this session:",
        "",
        &format!("> {g}"),
        "",
        "Keep this objective in mind across turns. When you are confident it has been fully accomplished, call the `mcp__claudius_goal__report_goal_achieved` tool with a one-sentence summary. If the goal itself sets a limit (for example \"or stop after 20 turns\") and only that limit ends it before the objective is met, call the tool with `outcome: \"limit_reached\"` instead. Otherwise, do not call it for partial progress, and don't bring the goal up unprompted.",
    ]
    .join("\n")
}

/// The goal tool's description (CC 2.1.354: it also closes a goal that only
/// its user-written limit ended).
const GOAL_TOOL_DESCRIPTION: &str = "Report that the user's stated session goal has ended. Call it with outcome \"achieved\" when the goal is genuinely complete — never for partial progress or intermediate steps. If the user wrote a limit into the goal itself (e.g. \"… or stop after 20 turns\") and only that limit ended it without the objective being met — and you can tell from the conversation that it has passed — call it with outcome \"limit_reached\" instead. Don't use limit_reached for being blocked or giving up — only for a limit the user wrote. Calling it closes the goal in the UI.";
const GOAL_TOOL_SUMMARY_DESCRIPTION: &str = "One sentence: what was accomplished, or (limit_reached) where things stand when the limit hit.";
const GOAL_TOOL_OUTCOME_DESCRIPTION: &str = "How the goal ended. \"achieved\" (default): the objective was met. \"limit_reached\": only a limit the user wrote into the goal ended it.";
const GOAL_OUTCOMES: [&str; 2] = ["achieved", "limit_reached"];

/// zod's name for a value's type in an `invalid_type` issue.
fn zod_received(v: Option<&Value>) -> &'static str {
    match v {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

/// The goal tool's arguments as the McpServer's zod check reads them: the
/// summary and how the goal ended (`outcome: "limit_reached"` is `Limit`,
/// absent or `"achieved"` is `Achieved`), or the error result's text for
/// arguments that don't fit the shape (`JSON.stringify(issues, null, 2)`,
/// issues in shape order).
fn goal_tool_args(args: &Value) -> Result<(String, sessions_db::GoalEndedBy), String> {
    let invalid = |issues: Vec<Value>| {
        format!(
            "MCP error -32602: Input validation error: Invalid arguments for tool report_goal_achieved: {}",
            claudius_agent::js::stringify_pretty(&Value::Array(issues))
        )
    };
    let Some(obj) = args.as_object() else {
        let received = zod_received(Some(args));
        return Err(invalid(vec![json!({
            "expected": "object",
            "code": "invalid_type",
            "path": [],
            "message": format!("Invalid input: expected object, received {received}"),
        })]));
    };
    let mut issues = Vec::new();
    let summary = obj.get("summary");
    if !summary.is_some_and(Value::is_string) {
        issues.push(json!({
            "expected": "string",
            "code": "invalid_type",
            "path": ["summary"],
            "message": format!("Invalid input: expected string, received {}", zod_received(summary)),
        }));
    }
    let outcome = obj.get("outcome");
    if outcome.is_some_and(|o| !o.as_str().is_some_and(|o| GOAL_OUTCOMES.contains(&o))) {
        issues.push(json!({
            "code": "invalid_value",
            "values": GOAL_OUTCOMES,
            "path": ["outcome"],
            "message": "Invalid option: expected one of \"achieved\"|\"limit_reached\"",
        }));
    }
    if !issues.is_empty() {
        return Err(invalid(issues));
    }
    let ended_by = if outcome.and_then(Value::as_str) == Some("limit_reached") {
        sessions_db::GoalEndedBy::Limit
    } else {
        sessions_db::GoalEndedBy::Achieved
    };
    Ok((
        summary.and_then(Value::as_str).unwrap_or("").to_owned(),
        ended_by,
    ))
}

/// Whether a call is to Claudius's own goal tool, by its full name. `server`: `{name, source}`, where the CLI sends one.
fn is_goal_tool(tool_name: &str, server: Option<&Value>) -> bool {
    let source = server.and_then(|s| s.get("source"));
    tool_name == GOAL_TOOL_NAME && source.is_none_or(|s| s == "sdk")
}

/// The goal tool's reply to the model: what changed, truthfully.
fn goal_tool_reply(changed: bool, ended_by: sessions_db::GoalEndedBy) -> &'static str {
    if !changed {
        "Nothing changed: there is no active session goal, or it has already ended."
    } else if ended_by == sessions_db::GoalEndedBy::Limit {
        "Recorded: the session goal ended because its limit was reached."
    } else {
        "Recorded: the session goal is marked achieved."
    }
}

/// `joinSystemPromptAppends` — trimmed, non-empty parts joined by a blank line.
pub fn join_system_prompt_appends(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|p| js::trim(p))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Bridges the agent crate's callback traits to a (weakly held) session.
struct SessionPermissions(Weak<Session>);

#[async_trait]
impl CanUseTool for SessionPermissions {
    async fn can_use_tool(
        &self,
        tool_name: &str,
        input: Value,
        ctx: ToolPermissionContext,
    ) -> Option<PermissionResult> {
        let Some(s) = self.0.upgrade() else {
            return Some(PermissionResult::deny("Aborted"));
        };
        Some(s.can_use_tool(tool_name, input, ctx).await)
    }
}

#[async_trait]
impl OnElicitation for SessionPermissions {
    async fn on_elicitation(&self, req: ElicitationRequest) -> Option<Value> {
        let Some(s) = self.0.upgrade() else {
            return Some(json!({"action": "cancel"}));
        };
        Some(s.on_elicitation(req).await)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_folder_can_only_be_stricter_with_messages_from_other_sessions() {
        let policy = |user: Value, project: Value, local: Value| {
            inbound_policy(Some(&user), Some(&project), Some(&local)).map(str::to_owned)
        };
        let none = Value::Null;
        for (user, project, local, want) in [
            (json!("accept"), json!("refuse"), none.clone(), "refuse"),
            (json!("accept"), json!("refuse"), json!("hold"), "hold"),
            (json!("accept"), json!("refuse"), json!("accept"), "accept"),
            (json!("refuse"), json!("accept"), none.clone(), "refuse"),
            (json!("hold"), json!(1), json!("no"), "hold"),
        ] {
            assert_eq!(policy(user, project, local).as_deref(), Some(want));
        }
        assert_eq!(policy(none.clone(), json!("refuse"), none), None);
    }

    /// S28: the broadcast / capture golden (`session/tests/stream_golden.rs`).
    mod stream_golden;

    /// A `State` as `Session::new` seeds it.
    fn todo_state() -> State {
        State {
            latest_user_prompt_at: f64::NEG_INFINITY,
            latest_todos_at: f64::NEG_INFINITY,
            ..Default::default()
        }
    }

    fn sdk(message: Value, at: f64) -> Value {
        json!({"type": "sdk", "message": message, "at": at})
    }

    fn uses(blocks: Value, at: f64) -> Value {
        sdk(
            json!({"type": "assistant", "message": {"role": "assistant", "content": blocks}}),
            at,
        )
    }

    fn results(blocks: Value, at: f64) -> Value {
        sdk(
            json!({"type": "user", "message": {"role": "user", "content": blocks}}),
            at,
        )
    }

    #[test]
    fn only_the_goal_tool_itself_needs_no_card() {
        let from = |source: &str| json!({"name": "claudius_goal", "source": source});
        assert!(is_goal_tool(GOAL_TOOL_NAME, None));
        assert!(is_goal_tool(GOAL_TOOL_NAME, Some(&from("sdk"))));
        assert!(!is_goal_tool(GOAL_TOOL_NAME, Some(&from("project"))));
        for other in ["mcp__claudius_goal__x__run", "mcp__claudius_goal__other"] {
            assert!(!is_goal_tool(other, None), "{other}");
        }
    }

    /// CC 2.1.354 goal limit: the tool's `outcome`, checked as the
    /// McpServer's zod schema checks it (text recorded from the real SDK),
    /// and its reply saying truthfully what changed.
    #[test]
    fn goal_tool_reads_its_outcome_and_replies_truthfully() {
        use sessions_db::GoalEndedBy::{Achieved, Limit};
        let ok = |v: Value| goal_tool_args(&v).unwrap();
        assert_eq!(ok(json!({"summary": "s"})), ("s".to_owned(), Achieved));
        assert_eq!(
            ok(json!({"summary": "s", "outcome": "achieved"})),
            ("s".to_owned(), Achieved)
        );
        assert_eq!(
            ok(json!({"summary": "s", "outcome": "limit_reached"})),
            ("s".to_owned(), Limit)
        );
        // Unknown keys pass, as zod's default object does.
        assert_eq!(
            ok(json!({"summary": "s", "extra": 1})),
            ("s".to_owned(), Achieved)
        );
        assert_eq!(
            goal_tool_args(&json!({"outcome": "gave_up"})).unwrap_err(),
            "MCP error -32602: Input validation error: Invalid arguments for tool report_goal_achieved: [\n  {\n    \"expected\": \"string\",\n    \"code\": \"invalid_type\",\n    \"path\": [\n      \"summary\"\n    ],\n    \"message\": \"Invalid input: expected string, received undefined\"\n  },\n  {\n    \"code\": \"invalid_value\",\n    \"values\": [\n      \"achieved\",\n      \"limit_reached\"\n    ],\n    \"path\": [\n      \"outcome\"\n    ],\n    \"message\": \"Invalid option: expected one of \\\"achieved\\\"|\\\"limit_reached\\\"\"\n  }\n]"
        );
        assert!(goal_tool_args(&json!({"summary": "s", "outcome": null})).is_err());
        assert_eq!(
            goal_tool_reply(false, Limit),
            "Nothing changed: there is no active session goal, or it has already ended."
        );
        assert_eq!(
            goal_tool_reply(true, Limit),
            "Recorded: the session goal ended because its limit was reached."
        );
        assert_eq!(
            goal_tool_reply(true, Achieved),
            "Recorded: the session goal is marked achieved."
        );
    }

    /// CC 2.1.354: an ended goal leaves the system prompt; an active one
    /// tells the model about `outcome: "limit_reached"`.
    #[test]
    fn goal_prompt_names_the_limit_outcome_and_drops_an_ended_goal() {
        let mut g = SessionGoal {
            goal: Some("Fix it or stop after 20 turns".into()),
            ..Default::default()
        };
        let text = goal_system_prompt_append(&g);
        assert!(text.contains("> Fix it or stop after 20 turns"));
        assert!(text.contains("call the tool with `outcome: \"limit_reached\"` instead."));
        g.achieved = true;
        g.ended_by = Some(sessions_db::GoalEndedBy::Limit);
        assert_eq!(goal_system_prompt_append(&g), "");
    }

    /// CC 2.1.354: a goal ended by its limit can still be upgraded to
    /// achieved; any other second call changes nothing.
    #[test]
    fn a_limit_ended_goal_upgrades_to_achieved_once() {
        use sessions_db::GoalEndedBy::{Achieved, Limit};
        test_home();
        test_config_dir();
        let cwd = tempfile::tempdir().unwrap();
        let s = Session::new(SessionOptions {
            cwd: Some(cwd.path().display().to_string()),
            ..Default::default()
        })
        .unwrap();
        assert!(!s.mark_goal_achieved("no goal yet", Achieved).unwrap());
        let g =
            sessions_db::set_session_goal(&s.cwd, &s.id, "Fix it or stop after 20 turns").unwrap();
        s.with(|st| st.goal = g);
        let (tx, mut rx) = mpsc::unbounded_channel();
        s.with(|st| st.subs.push(Sub { id: 1, tx }));

        assert!(s.mark_goal_achieved("Stopped at 20 turns.", Limit).unwrap());
        let ev = rx.try_recv().unwrap();
        assert_eq!(ev["type"], "goal_changed");
        assert_eq!(ev["endedBy"], "limit");
        assert!(!s.mark_goal_achieved("Stopped again.", Limit).unwrap());
        assert!(
            s.mark_goal_achieved("Fixed the retry path.", Achieved)
                .unwrap()
        );
        assert_eq!(rx.try_recv().unwrap()["endedBy"], "achieved");
        assert!(!s.mark_goal_achieved("Twice.", Achieved).unwrap());
        assert!(!s.mark_goal_achieved("Back to limit?", Limit).unwrap());
        assert!(rx.try_recv().is_err());
        let read = sessions_db::get_session_goal(&s.cwd, &s.id);
        assert_eq!(read.ended_by, Some(Achieved));
        assert_eq!(read.summary.as_deref(), Some("Fixed the retry path."));
    }

    /// The token-expiry check rides the first live init, from inside its
    /// broadcast: subscribers get the nudge first, the buffer keeps the init
    /// first. A replayed init runs no check.
    #[test]
    fn the_token_nudge_rides_the_first_live_init() {
        let mut st = todo_state();
        let (tx, mut rx) = mpsc::unbounded_channel();
        st.subs.push(Sub { id: 1, tx });
        let expires_at = (now_ms() + 3_600_000) as f64;
        st.active_profile_expires_at = Some(expires_at);
        let init = sdk(json!({"type": "system", "subtype": "init"}), 1.0);
        st.is_replaying = true;
        st.broadcast(init.clone());
        st.is_replaying = false;
        assert!(!st.nudges.token_expiring_nudge_fired);
        st.broadcast(sdk(json!({"type": "system", "subtype": "status"}), 2.0));
        st.broadcast(init.clone());
        st.broadcast(init);
        let live: Vec<Arc<Value>> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        let types = |evs: &[Arc<Value>]| {
            evs.iter()
                .map(|e| ev_type(e).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            types(&live),
            ["sdk", "sdk", "token_expiring_required", "sdk", "sdk"]
        );
        assert_eq!(
            types(&st.buffer),
            ["sdk", "sdk", "sdk", "token_expiring_required", "sdk"]
        );
        assert_eq!(
            *live[2],
            json!({"type": "token_expiring_required", "expiresAt": crate::js_num(expires_at)})
        );
    }

    #[test]
    fn todo_writes_bounce_off_the_cutoff() {
        let mut st = todo_state();
        let write = |items: Value| json!([{"type": "tool_use", "id": "t", "name": "TodoWrite", "input": {"todos": items}}]);
        st.broadcast(uses(write(json!([{"content": "new"}])), 200.0));
        // An older write (a pre-clear replay) loses; an equal one wins.
        st.broadcast(uses(write(json!([{"content": "old"}])), 100.0));
        assert_eq!(st.latest_todos, Some(vec![json!({"content": "new"})]));
        st.broadcast(uses(write(json!([{"content": "same"}])), 200.0));
        assert_eq!(st.latest_todos, Some(vec![json!({"content": "same"})]));
        // Older TaskCreate / TaskList results bounce too.
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "c1", "name": "TaskCreate", "input": {"subject": "x"}}]),
            150.0,
        ));
        assert_eq!(st.latest_todos.as_ref().unwrap().len(), 1);
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "l1", "name": "TaskList", "input": {}}]),
            150.0,
        ));
        st.broadcast(results(
            json!([{"type": "tool_result", "tool_use_id": "l1", "content": "#1 [pending] stale"}]),
            150.0,
        ));
        assert_eq!(st.latest_todos, Some(vec![json!({"content": "same"})]));
        assert!(
            st.pending_task_lists.is_empty(),
            "the id is consumed either way"
        );
        // A non-array `todos` leaves the list but still rearms the counter.
        st.turns_since_todo_write = 4;
        st.broadcast(uses(write(json!("nope")), 300.0));
        assert_eq!(st.latest_todos, Some(vec![json!({"content": "same"})]));
        assert_eq!(st.turns_since_todo_write, 0);
        assert_eq!(st.latest_todos_at, 200.0);
    }

    #[test]
    fn task_create_dedupes_and_task_update_needs_a_list() {
        let mut st = todo_state();
        let update = json!([{"type": "tool_use", "id": "u", "name": "TaskUpdate", "input": {"taskId": "1", "status": "completed"}}]);
        st.broadcast(uses(update.clone(), 1.0));
        assert_eq!(st.latest_todos, None, "no list, no update");
        let create = json!([{"type": "tool_use", "id": "c", "name": "TaskCreate", "input": {"subject": "S", "activeForm": 5}}]);
        st.broadcast(uses(create.clone(), 2.0));
        st.broadcast(uses(create.clone(), 3.0));
        assert_eq!(
            st.latest_todos,
            Some(vec![
                json!({"id": "c", "content": "S", "status": "pending"})
            ]),
            "pending twice: one entry; a non-string activeForm drops out"
        );
        // An unrecognized result shape leaves the temp id.
        st.broadcast(results(
            json!([{"type": "tool_result", "tool_use_id": "c", "content": "done"}]),
            4.0,
        ));
        assert_eq!(st.latest_todos.as_ref().unwrap()[0]["id"], "c");
        // Still present under its id: a replayed TaskCreate is skipped.
        st.broadcast(uses(create, 5.0));
        assert_eq!(st.latest_todos.as_ref().unwrap().len(), 1);
        // Empty taskId, empty status, empty subject: no change.
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "u2", "name": "TaskUpdate", "input": {"taskId": "", "status": "deleted"}}]),
            6.0,
        ));
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "u3", "name": "TaskUpdate", "input": {"taskId": "c", "status": "", "subject": ""}}]),
            7.0,
        ));
        assert_eq!(
            st.latest_todos,
            Some(vec![
                json!({"id": "c", "content": "S", "status": "pending"})
            ])
        );
        // A TaskCreate without a string id adds nothing.
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": 9, "name": "TaskCreate", "input": {"subject": "n"}}]),
            8.0,
        ));
        assert_eq!(st.latest_todos.as_ref().unwrap().len(), 1);
    }

    #[test]
    fn replay_and_subagents_stay_out_of_the_live_counters() {
        let mut st = todo_state();
        st.latest_todos = Some(vec![json!({"id": "1", "status": "pending"})]);
        let bash = |n: usize| {
            Value::Array(
                (0..n)
                    .map(|i| json!({"type": "tool_use", "id": format!("b{i}"), "name": "Bash", "input": {}}))
                    .collect(),
            )
        };
        st.is_replaying = true;
        st.broadcast(uses(bash(20), 1.0));
        assert_eq!(
            st.tool_uses_since_todo_touch, 0,
            "replayed tool uses don't count"
        );
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "l", "name": "TaskList", "input": {}}]),
            2.0,
        ));
        st.broadcast(results(
            json!([{"type": "tool_result", "tool_use_id": "l", "content": "#1 [completed] a"}]),
            2.0,
        ));
        assert!(
            !st.todos_rebuilt_from_task_list_this_turn,
            "replay doesn't arm the suppression"
        );
        assert_eq!(st.latest_todos.as_ref().unwrap()[0]["status"], "completed");
        st.is_replaying = false;
        // A subagent's messages (any truthy parent) are ignored outright.
        let mut nested = uses(bash(20), 3.0);
        nested["message"]["parent_tool_use_id"] = json!(7);
        st.broadcast(nested);
        assert_eq!(st.tool_uses_since_todo_touch, 0);
        // No open items: counting goes on, but nothing is queued.
        st.broadcast(uses(bash(12), 4.0));
        assert_eq!(st.tool_uses_since_todo_touch, 12);
        assert!(st.mid_turn_reminders.is_empty());
        // A live TaskList result arms it and resets the counter.
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "l2", "name": "TaskList", "input": {}}]),
            5.0,
        ));
        st.broadcast(results(
            json!([{"type": "tool_result", "tool_use_id": "l2", "content": [{"type": "text", "text": "#2 [pending] "}, {"type": "text", "text": "b"}]}]),
            5.0,
        ));
        assert!(st.todos_rebuilt_from_task_list_this_turn);
        assert_eq!(st.tool_uses_since_todo_touch, 0);
        assert_eq!(
            st.latest_todos,
            Some(vec![
                json!({"id": "2", "content": "b", "status": "pending"})
            ])
        );
        // An error result consumes the id and changes nothing.
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "l3", "name": "TaskList", "input": {}}]),
            6.0,
        ));
        st.broadcast(results(
            json!([{"type": "tool_result", "tool_use_id": "l3", "is_error": 1, "content": ""}]),
            6.0,
        ));
        assert!(st.pending_task_lists.is_empty());
        assert_eq!(st.latest_todos.as_ref().unwrap().len(), 1);
    }

    #[test]
    fn touches_restart_the_count_and_non_touches_dont() {
        let mut st = todo_state();
        st.latest_todos = Some(vec![json!({"id": "1", "status": "pending"})]);
        let bash = |n: usize| {
            uses(
                Value::Array(
                    (0..n)
                        .map(|i| json!({"type": "tool_use", "id": format!("b{i}"), "name": "Bash", "input": {}}))
                        .collect(),
                ),
                10.0,
            )
        };
        let one = |id: Value, name: &str, input: Value| {
            uses(
                json!([{"type": "tool_use", "id": id, "name": name, "input": input}]),
                10.0,
            )
        };
        for (id, name, input) in [
            (
                "w",
                "TodoWrite",
                json!({"todos": [{"id": "1", "status": "pending"}]}),
            ),
            ("c", "TaskCreate", json!({"subject": "n"})),
            (
                "u",
                "TaskUpdate",
                json!({"taskId": "1", "status": "pending"}),
            ),
        ] {
            st.broadcast(bash(11));
            st.broadcast(one(json!(id), name, input));
            assert_eq!(
                st.tool_uses_since_todo_touch, 0,
                "{name} restarts the count"
            );
        }
        assert!(st.mid_turn_reminders.is_empty());
        // Neither counted nor a touch: a TaskList use (its result touches),
        // an empty taskId, a TaskCreate without a string id.
        st.broadcast(bash(5));
        st.broadcast(one(json!("l"), "TaskList", json!({})));
        st.broadcast(one(json!("u2"), "TaskUpdate", json!({"taskId": ""})));
        st.broadcast(one(json!(7), "TaskCreate", json!({"subject": "n"})));
        assert_eq!(st.tool_uses_since_todo_touch, 5);
    }

    #[test]
    fn a_pending_create_isnt_re_added_after_a_replace() {
        let mut st = todo_state();
        let create = uses(
            json!([{"type": "tool_use", "id": "c", "name": "TaskCreate", "input": {"subject": "S"}}]),
            1.0,
        );
        st.broadcast(create.clone());
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "w", "name": "TodoWrite", "input": {"todos": []}}]),
            1.0,
        ));
        st.broadcast(create);
        assert_eq!(st.latest_todos, Some(vec![]));
    }

    #[test]
    fn result_text_parts_and_prompts_follow_js() {
        let mut st = todo_state();
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "l", "name": "TaskList", "input": {}}]),
            1.0,
        ));
        // `c?.type === "text" && c.text` then `+=`: falsy texts and other
        // part types drop out, a truthy number prints.
        st.broadcast(results(
            json!([{"type": "tool_result", "tool_use_id": "l", "content": [
                {"type": "text", "text": "#1 [pending] a"},
                {"type": "text", "text": 0},
                {"type": "text", "text": 5},
                {"type": "text", "text": null},
                {"type": "text", "text": false},
                {"type": "image", "text": "Z"},
                {"text": "Y"},
            ]}]),
            1.0,
        ));
        assert_eq!(
            st.latest_todos,
            Some(vec![
                json!({"id": "1", "content": "a5", "status": "pending"})
            ])
        );
        // A prompt needs a truthy uuid.
        let prompt = |uuid: &str| {
            sdk(
                json!({"type": "user", "uuid": uuid, "message": {"role": "user", "content": "hi"}}),
                2.0,
            )
        };
        st.broadcast(prompt(""));
        assert_eq!(st.latest_user_prompt, None);
        st.broadcast(prompt("u1"));
        assert_eq!(st.latest_user_prompt.as_ref().unwrap()["uuid"], "u1");
    }

    fn todo_list(statuses: &[&str]) -> Vec<Value> {
        statuses
            .iter()
            .enumerate()
            .map(|(i, s)| json!({"id": i.to_string(), "content": format!("t{i}"), "status": s}))
            .collect()
    }

    /// The `todosStale` of every buffered `session_snapshot`.
    fn stale_flags(st: &State) -> Vec<Value> {
        st.buffer
            .iter()
            .filter(|e| e["type"] == "session_snapshot")
            .map(|e| e["todosStale"].clone())
            .collect()
    }

    #[test]
    fn turn_end_flags_then_clears_a_list_that_stops_moving() {
        let mut st = todo_state();
        let list = todo_list(&["pending", "pending", "pending"]);
        st.latest_todos = Some(list.clone());
        st.tool_uses_since_todo_touch = 5;
        st.fired_mid_turn_todo_reminder_this_turn = true;
        // A fresh list is no progress against (0 done, 0 total).
        assert_eq!(st.todos_turn_end(), None);
        assert_eq!(
            (
                st.tool_uses_since_todo_touch,
                st.fired_mid_turn_todo_reminder_this_turn
            ),
            (0, false)
        );
        assert_eq!(st.turns_todos_no_progress, 1);
        assert_eq!(
            st.take_reminders(),
            wrap_reminder(&todos::todos_current_reminder_body(&list))
        );
        assert_eq!(st.todos_turn_end(), None);
        assert!(!st.todos_stale && stale_flags(&st).is_empty());
        // The third flags it, repainting with the live list; the fourth
        // doesn't repaint.
        assert_eq!(st.todos_turn_end(), None);
        assert!(st.todos_stale);
        let flagged = st.buffer.last().unwrap();
        assert_eq!(
            (flagged["todos"].clone(), flagged["todosStale"].clone()),
            (Value::Array(list.clone()), json!(true))
        );
        assert_eq!(st.todos_turn_end(), None);
        assert_eq!(stale_flags(&st), [json!(true)]);
        // One more done is progress: un-staled, count restarted.
        st.latest_todos.as_mut().unwrap()[0]["status"] = json!("completed");
        assert_eq!(st.todos_turn_end(), None);
        assert_eq!(st.turns_todos_no_progress, 0);
        assert_eq!(stale_flags(&st), [json!(true), json!(false)]);
        // Reopening or adding isn't; a shorter list is.
        st.latest_todos.as_mut().unwrap()[0]["status"] = json!("pending");
        st.todos_turn_end();
        assert_eq!(st.turns_todos_no_progress, 1);
        st.latest_todos
            .as_mut()
            .unwrap()
            .push(json!({"id": "9", "status": "pending"}));
        st.todos_turn_end();
        assert_eq!(st.turns_todos_no_progress, 2);
        st.latest_todos.as_mut().unwrap().pop();
        st.todos_turn_end();
        assert_eq!(st.turns_todos_no_progress, 0);
        // The sixth turn without progress asks for the stale clear, and
        // queues no reminder.
        for _ in 1..=5 {
            assert_eq!(st.todos_turn_end(), None);
        }
        st.take_reminders();
        assert_eq!(st.todos_turn_end(), Some(TodosClearReason::Stale));
        assert_eq!(st.take_reminders(), "");
    }

    #[test]
    fn turn_end_clears_a_done_list_unless_a_task_list_just_rebuilt_it() {
        let mut st = todo_state();
        let rearm = |st: &mut State| {
            st.turns_todos_no_progress = 4;
            st.last_todos_done_count = 1;
            st.last_todos_total_count = 3;
            st.todos_rebuilt_from_task_list_this_turn = true;
        };
        let progress = |st: &State| {
            (
                st.turns_todos_no_progress,
                st.last_todos_done_count,
                st.last_todos_total_count,
                st.todos_rebuilt_from_task_list_this_turn,
            )
        };
        st.latest_todos = Some(todo_list(&["completed", "completed"]));
        rearm(&mut st);
        // Rebuilt by a TaskList this turn: shown for one turn.
        assert_eq!(st.todos_turn_end(), None);
        assert_eq!(progress(&st), (0, 0, 0, false));
        assert_eq!(st.todos_turn_end(), Some(TodosClearReason::Completed));
        assert_eq!(st.take_reminders(), "");
        // "Completed" only, exactly.
        st.latest_todos = Some(todo_list(&["completed", "Completed"]));
        assert_eq!(st.todos_turn_end(), None);
        // No list or an empty one: nothing to keep in view; the baseline
        // restarts.
        // (An empty list isn't an all-done one to clear, rebuilt or not.)
        for (list, rebuilt) in [
            (None, true),
            (None, false),
            (Some(vec![]), true),
            (Some(vec![]), false),
        ] {
            st.latest_todos = list;
            rearm(&mut st);
            st.todos_rebuilt_from_task_list_this_turn = rebuilt;
            st.take_reminders();
            assert_eq!(st.todos_turn_end(), None);
            assert_eq!(progress(&st), (0, 0, 0, false));
            assert_eq!(st.take_reminders(), "");
        }
    }

    #[test]
    fn item_actions_map_to_override_statuses() {
        let got: Vec<_> = ["complete", "reopen", "in_progress", "delete"]
            .into_iter()
            .map(|a| TodoItemAction::parse(a).unwrap().override_status())
            .collect();
        assert_eq!(got, ["completed", "pending", "in_progress", "deleted"]);
        for bad in ["", "Complete", "completed", "pending", "deleted", " delete"] {
            assert_eq!(TodoItemAction::parse(bad), None, "{bad:?}");
        }
    }

    fn overrides(pairs: &[(&str, &'static str)]) -> IndexMap<String, &'static str> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
    }

    fn override_ids(st: &State) -> Vec<&str> {
        st.manual_todo_overrides
            .keys()
            .map(String::as_str)
            .collect()
    }

    fn todo_write(id: &str, todos: Value, at: f64) -> Value {
        uses(
            json!([{"type": "tool_use", "id": id, "name": "TodoWrite", "input": {"todos": todos}}]),
            at,
        )
    }

    #[test]
    fn overrides_yield_to_live_touches_only() {
        let mut st = todo_state();
        st.manual_todo_overrides = overrides(&[
            ("a", "completed"),
            ("b", "deleted"),
            ("c", "in_progress"),
            ("u", "pending"),
            ("5", "completed"),
            ("d", "completed"),
        ]);
        // Replayed touches predate every surviving override: all kept.
        st.is_replaying = true;
        st.broadcast(todo_write(
            "w0",
            json!([{"id": "a", "content": "A", "status": "pending"}]),
            1.0,
        ));
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "u0", "name": "TaskUpdate", "input": {"taskId": "u", "status": "completed"}}]),
            1.0,
        ));
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "c", "name": "TaskCreate", "input": {"subject": "C"}}]),
            1.0,
        ));
        assert_eq!(override_ids(&st), ["a", "b", "c", "u", "5", "d"]);
        st.is_replaying = false;
        // A live TodoWrite drops the overrides of its non-empty string ids.
        st.broadcast(todo_write(
            "w1",
            json!([{"id": "a", "content": "A", "status": "pending"}, {"id": 5}, {"id": ""}, null, "b"]),
            2.0,
        ));
        assert_eq!(override_ids(&st), ["b", "c", "u", "5", "d"]);
        // One the cutoff bounces drops nothing.
        st.broadcast(todo_write("w2", json!([{"id": "b"}]), 1.5));
        assert_eq!(override_ids(&st), ["b", "c", "u", "5", "d"]);
        // TaskUpdate drops its id even when the list lacks it.
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "u1", "name": "TaskUpdate", "input": {"taskId": "u", "status": "completed"}}]),
            3.0,
        ));
        assert_eq!(override_ids(&st), ["b", "c", "5", "d"]);
        // TaskCreate drops the override under its temp id, unless it's a
        // duplicate that returns first.
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "c", "name": "TaskCreate", "input": {"subject": "C"}},
                   {"type": "tool_use", "id": "d", "name": "TaskCreate", "input": {"subject": "D"}}]),
            4.0,
        ));
        assert_eq!(override_ids(&st), ["b", "c", "5"]);
    }

    #[test]
    fn overrides_follow_promotion_and_survive_a_task_list() {
        let mut st = todo_state();
        let create = |id: &str, at: f64| {
            uses(
                json!([{"type": "tool_use", "id": id, "name": "TaskCreate", "input": {"subject": id}}]),
                at,
            )
        };
        let created = |id: &str, n: &str, at: f64| {
            results(
                json!([{"type": "tool_result", "tool_use_id": id, "content": format!("Task #{n} created successfully: {id}")}]),
                at,
            )
        };
        // Clicked between the tool use and its result: the edit moves to
        // the real id (replacing one already there, in its place; the rest
        // keep their order, as after a JS `delete`).
        st.broadcast(create("toolu_t", 1.0));
        st.manual_todo_overrides = overrides(&[
            ("7", "pending"),
            ("toolu_t", "completed"),
            ("y", "pending"),
            ("z", "deleted"),
        ]);
        st.broadcast(created("toolu_t", "7", 2.0));
        assert_eq!(override_ids(&st), ["7", "y", "z"]);
        assert_eq!(st.manual_todo_overrides["7"], "completed");
        // A failed create or an unparsed result moves nothing.
        st.broadcast(create("toolu_e", 3.0));
        st.manual_todo_overrides
            .insert("toolu_e".into(), "completed");
        st.broadcast(results(
            json!([{"type": "tool_result", "tool_use_id": "toolu_e", "content": "Task #8 created", "is_error": true}]),
            3.0,
        ));
        st.broadcast(create("toolu_q", 3.0));
        st.manual_todo_overrides.insert("toolu_q".into(), "deleted");
        st.broadcast(results(
            json!([{"type": "tool_result", "tool_use_id": "toolu_q", "content": "done"}]),
            3.0,
        ));
        assert_eq!(override_ids(&st), ["7", "y", "z", "toolu_e", "toolu_q"]);
        // On replay too.
        st.is_replaying = true;
        st.broadcast(create("toolu_r", 4.0));
        st.manual_todo_overrides
            .insert("toolu_r".into(), "in_progress");
        st.broadcast(created("toolu_r", "9", 4.0));
        st.is_replaying = false;
        assert_eq!(st.manual_todo_overrides.get("9"), Some(&"in_progress"));
        assert!(!st.manual_todo_overrides.contains_key("toolu_r"));
        // A TaskList rebuild is a read: the edits paint over it.
        st.broadcast(uses(
            json!([{"type": "tool_use", "id": "l", "name": "TaskList", "input": {}}]),
            5.0,
        ));
        st.broadcast(results(
            json!([{"type": "tool_result", "tool_use_id": "l", "content": "#7 [pending] a\n#z [pending] b\n#9 [completed] c\n#4 [pending] d"}]),
            5.0,
        ));
        assert_eq!(
            st.latest_todos,
            Some(vec![
                json!({"id": "7", "content": "a", "status": "completed"}),
                json!({"id": "9", "content": "c", "status": "in_progress"}),
                json!({"id": "4", "content": "d", "status": "pending"}),
            ])
        );
    }

    #[test]
    fn applying_overrides_counts_what_took() {
        let mut st = todo_state();
        st.manual_todo_overrides = overrides(&[
            ("1", "completed"),
            ("2", "deleted"),
            ("9", "pending"),
            ("3", "in_progress"),
            ("8", "deleted"),
        ]);
        assert_eq!(st.apply_manual_todo_overrides(), 0);
        st.latest_todos = Some(vec![]);
        assert_eq!(st.apply_manual_todo_overrides(), 0);
        st.latest_todos = Some(vec![
            json!({"id": "1", "content": "a", "status": "pending", "activeForm": "A"}),
            json!({"id": "2"}),
            json!({"content": "no id"}),
            json!({"id": "3", "content": "c"}),
            json!({"id": "3", "content": "dup"}),
            json!({"id": 9, "status": "pending"}),
        ]);
        // 1, 2 and 3 (once for both copies); 9 and 8 match nothing.
        assert_eq!(st.apply_manual_todo_overrides(), 3);
        let list = st.latest_todos.clone().unwrap();
        assert_eq!(
            list,
            vec![
                json!({"id": "1", "content": "a", "status": "completed", "activeForm": "A"}),
                json!({"content": "no id"}),
                json!({"id": "3", "content": "c", "status": "in_progress"}),
                json!({"id": "3", "content": "dup", "status": "in_progress"}),
                json!({"id": 9, "status": "pending"}),
            ]
        );
        // `{...entry, status}`: an existing key keeps its place, a new one
        // goes last.
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&list[0]), ["id", "content", "status", "activeForm"]);
        assert_eq!(keys(&list[2]), ["id", "content", "status"]);
    }

    #[test]
    fn replayed_edits_flag_the_worktree_once() {
        let mut st = todo_state();
        st.is_replaying = true;
        let edit = |name: &str, input: Value| {
            uses(
                json!([{"type": "tool_use", "id": "e", "name": name, "input": input}]),
                1.0,
            )
        };
        st.broadcast(edit("Edit", json!({"file_path": "/r/src/a.ts"})));
        st.broadcast(edit(
            "Write",
            json!({"file_path": "/r/.claude/worktrees/x/a.ts"}),
        ));
        st.broadcast(edit(
            "MultiEdit",
            json!({"file_path": "/r/.claude/worktrees/x/b.ts"}),
        ));
        // `file_path: ""` is a string, so `notebook_path` isn't consulted.
        st.broadcast(edit(
            "NotebookEdit",
            json!({"file_path": "", "notebook_path": "/r/.claude/worktrees/y/n.ipynb"}),
        ));
        st.broadcast(edit(
            "NotebookEdit",
            json!({"file_path": 3, "notebook_path": "/r/.claude/worktrees/z/n.ipynb"}),
        ));
        st.broadcast(edit(
            "Read",
            json!({"file_path": "/r/.claude/worktrees/w/a.ts"}),
        ));
        let cwds: Vec<&Value> = st
            .buffer
            .iter()
            .filter(|e| e["type"] == "cwd_changed")
            .map(|e| &e["cwd"])
            .collect();
        assert_eq!(
            cwds,
            vec!["/r/.claude/worktrees/x", "/r/.claude/worktrees/z"]
        );
    }

    /// CC 2.1.337 (`ee127e27`): each `cwd_changed` says what moved the cwd.
    /// A `cd` goes out even to the folder the edit heuristic (or an earlier
    /// `cd`) already reported; the other sources stay deduped. A new
    /// subscriber gets the current value as `resync`.
    #[tokio::test]
    async fn cwd_changes_carry_their_source() {
        test_config_dir();
        let cwd = tempfile::tempdir().unwrap();
        let s = Session::new(SessionOptions {
            cwd: Some(cwd.path().display().to_string()),
            ..Default::default()
        })
        .unwrap();
        let wt = "/r/.claude/worktrees/x";
        s.broadcast_cwd(wt, "worktree");
        s.broadcast_cwd(wt, "worktree");
        s.broadcast_cwd(wt, "subagent");
        s.broadcast_cwd(wt, "cd");
        s.broadcast_cwd(wt, "cd");
        s.broadcast_cwd("/r/sub", "subagent");
        s.broadcast_cwd("", "cd");
        let events: Vec<Value> = s.with(|st| {
            st.buffer
                .iter()
                .filter(|e| e["type"] == "cwd_changed")
                .map(|e| Value::clone(e))
                .collect()
        });
        assert_eq!(
            events,
            vec![
                json!({"type": "cwd_changed", "cwd": wt, "source": "worktree"}),
                json!({"type": "cwd_changed", "cwd": wt, "source": "cd"}),
                json!({"type": "cwd_changed", "cwd": wt, "source": "cd"}),
                json!({"type": "cwd_changed", "cwd": "/r/sub", "source": "subagent"}),
            ]
        );
        let mut sub = s.subscribe(None, None);
        let mut resync = Vec::new();
        while let Ok(ev) = sub.try_recv() {
            if ev["type"] == "cwd_changed" && ev["source"] == "resync" {
                resync.push(ev);
            }
        }
        assert_eq!(
            resync,
            vec![json!({"type": "cwd_changed", "cwd": "/r/sub", "source": "resync"})]
        );
    }

    /// A private Claude Code config dir for this test binary, so nothing
    /// touches the real `~/.claude/projects`.
    pub(crate) fn test_config_dir() -> &'static std::path::Path {
        static DIR: LazyLock<tempfile::TempDir> = LazyLock::new(|| {
            let d = tempfile::tempdir().unwrap();
            assert!(paths::set_config_dir_override(d.path().to_path_buf()));
            d
        });
        DIR.path()
    }

    fn wait_for(what: &str, f: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while !f() {
            assert!(
                start.elapsed() < std::time::Duration::from_secs(10),
                "timed out: {what}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// `jsonlResyncBusy`: while a resync is running, the watcher's timer
    /// re-arms instead of starting another; once it's done, the next firing
    /// resyncs; a dropped session stops the timer.
    #[tokio::test]
    async fn a_resync_in_flight_makes_the_watcher_wait() {
        let config = test_config_dir();
        let cwd = tempfile::tempdir().unwrap();
        let cwd = cwd.path().canonicalize().unwrap().display().to_string();
        let id = "0f1e2d3c-4b5a-4968-8776-655443322110";
        let s = Session::new(SessionOptions {
            id: Some(id.into()),
            cwd: Some(cwd.clone()),
            ..Default::default()
        })
        .unwrap();
        let dir = config
            .join("projects")
            .join(paths::sdk_project_dir_name(&cwd));
        std::fs::create_dir_all(&dir).unwrap();
        let line = |uuid: &str| {
            format!(
                "{}\n",
                json!({"type":"user","uuid":uuid,"parentUuid":null,"sessionId":id,"cwd":cwd,
                       "timestamp":"2026-03-04T05:06:07.000Z","message":{"role":"user","content":"x"}})
            )
        };
        std::fs::write(dir.join(format!("{id}.jsonl")), line("r1")).unwrap();
        let weak = Arc::downgrade(&s);
        let has = |uuid: &str| s.with(|st| st.buffer.iter().any(|e| e["message"]["uuid"] == uuid));

        // Hold the state lock so the resync stalls after it marks itself busy
        // (it reads the file, then locks to broadcast). No awaits meanwhile.
        {
            let held = s.st.lock().unwrap();
            assert_eq!(Session::fire_jsonl_resync(&weak), Fired::Started);
            wait_for("resync starts", || {
                s.jsonl_resync_busy.load(Ordering::SeqCst)
            });
            assert_eq!(Session::fire_jsonl_resync(&weak), Fired::Busy);
            drop(held);
        }
        wait_for("resync ends", || {
            !s.jsonl_resync_busy.load(Ordering::SeqCst)
        });
        assert!(has("r1"));

        std::fs::write(dir.join(format!("{id}.jsonl")), line("r1") + &line("r2")).unwrap();
        assert_eq!(Session::fire_jsonl_resync(&weak), Fired::Started);
        wait_for("second resync", || has("r2"));

        drop(s);
        assert_eq!(Session::fire_jsonl_resync(&weak), Fired::Gone);
    }

    #[test]
    fn worktree_detection() {
        assert_eq!(
            worktree_root_from_path("/r/.claude/worktrees/x/a.ts").as_deref(),
            Some("/r/.claude/worktrees/x")
        );
        assert_eq!(worktree_root_from_path("/r/src/a.ts"), None);
    }

    #[test]
    fn decisions_deserialize() {
        let d: PermissionDecision = serde_json::from_value(
            json!({"kind":"allow_always_save","destination":"userSettings"}),
        )
        .unwrap();
        assert_eq!(
            d,
            PermissionDecision::AllowAlwaysSave {
                destination: "userSettings".into()
            }
        );
        let p: PlanDecision =
            serde_json::from_value(json!({"kind":"accept","editedPlan":"x"})).unwrap();
        assert_eq!(
            p,
            PlanDecision::Accept {
                edited_plan: Some("x".into()),
                mode: None,
            }
        );
        let o: SessionOptions =
            serde_json::from_value(json!({"cwd":"/x","enable1mContext":true,"maxTurns":3}))
                .unwrap();
        assert_eq!(o.enable_1m_context, Some(true));
    }

    /// A private home (the per-project databases) for this test binary.
    pub(crate) fn test_home() -> &'static std::path::Path {
        static DIR: LazyLock<tempfile::TempDir> = LazyLock::new(|| {
            let d = tempfile::tempdir().unwrap();
            assert!(paths::set_home_override(d.path().to_path_buf()));
            d
        });
        DIR.path()
    }

    thread_local! {
        static TASK_CLOCK: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    }

    fn pinned_task_clock() -> i64 {
        TASK_CLOCK.with(std::cell::Cell::get)
    }

    /// CC 2.1.319: what `captureTaskState` counts as task activity for the
    /// keepalive (any task event, known task or not, and a subagent's own
    /// messages), and `hasLiveBackgroundAgents` is false once the process is
    /// gone.
    #[test]
    fn live_background_agents_follow_task_activity_and_the_process() {
        const HOUR: i64 = 60 * 60 * 1000;
        let t0 = 1_000_000_000_000;
        let mut st = State {
            task_clock: Some(pinned_task_clock),
            ..todo_state()
        };
        let at = |st: &mut State, hours: i64, message: Value| {
            TASK_CLOCK.with(|c| c.set(t0 + hours * HOUR));
            // `at` is the event's own stamp, not the activity clock.
            st.capture_task_state(&sdk(message, 0.0));
        };
        let live = |st: &State, hours: i64| st.has_live_background_agents(t0 + hours * HOUR);
        let start = json!({"type": "system", "subtype": "task_started", "task_id": "t1",
            "tool_use_id": "tu1", "task_type": "local_agent", "is_backgrounded": true});
        at(&mut st, 0, start);
        assert!(live(&st, 3));
        assert!(!live(&st, 4));
        let inner = json!({"type": "assistant", "parent_tool_use_id": "tu1",
            "message": {"role": "assistant", "content": []}});
        at(&mut st, 3, inner);
        assert!(live(&st, 6));
        assert!(!live(&st, 7));
        let other = json!({"type": "system", "subtype": "task_progress", "task_id": "unknown"});
        at(&mut st, 6, other);
        assert!(live(&st, 9));
        // Not a task event: no activity.
        at(&mut st, 8, json!({"type": "system", "subtype": "status"}));
        assert!(!live(&st, 10));

        assert!(live(&st, 7));
        st.done = true;
        assert!(!live(&st, 7));
    }

    fn unstarted(cwd: &tempfile::TempDir) -> Arc<Session> {
        test_home();
        test_config_dir();
        Session::new(SessionOptions {
            cwd: Some(cwd.path().display().to_string()),
            ..Default::default()
        })
        .unwrap()
    }

    /// GF882: a send reads the files Claude wrote. While one doesn't answer
    /// (a pipe nobody writes to) the chat does.
    #[cfg(unix)]
    #[test]
    fn the_chat_answers_while_a_send_reads_a_written_file() {
        let cwd = tempfile::tempdir().unwrap();
        let s = unstarted(&cwd);
        let (slow, same) = (cwd.path().join("slow"), cwd.path().join("same"));
        let made = std::process::Command::new("mkfifo").arg(&slow).status();
        assert!(made.unwrap().success());
        std::fs::write(&same, "as it was").unwrap();
        let (slow, same) = (slow.display().to_string(), same.display().to_string());
        let hash = crate::reminders::file_sha256(&same).unwrap();
        s.with(|st| {
            st.post_write_snapshots.record(&slow, "other".into());
            st.post_write_snapshots.record(&same, hash);
        });
        let sender = {
            let s = s.clone();
            std::thread::spawn(move || s.send_input("hello", &[], SendOptions::default()))
        };
        // Succeeds once the send has opened it.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut pipe = loop {
            use std::os::unix::fs::OpenOptionsExt;
            let mut opts = std::fs::OpenOptions::new();
            match opts.write(true).custom_flags(libc::O_NONBLOCK).open(&slow) {
                Ok(f) => break f,
                Err(_) => assert!(std::time::Instant::now() < end, "the send didn't read it"),
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let (tx, answered) = std::sync::mpsc::channel();
        let asker = {
            let s = s.clone();
            std::thread::spawn(move || tx.send(s.status()))
        };
        let answer = answered.recv_timeout(std::time::Duration::from_secs(2));
        // Written again meanwhile: the next message's business.
        if answer.is_ok() {
            s.with(|st| st.post_write_snapshots.record(&same, "newer".into()));
        }
        std::io::Write::write_all(&mut pipe, b"changed").unwrap();
        drop(pipe);
        sender.join().unwrap();
        asker.join().unwrap().unwrap();
        answer.expect("the chat waited for the file");
        let mut rx = s.input_rx.lock().unwrap().take().unwrap();
        let Ok(ToCli::Message(m)) = rx.try_recv() else {
            panic!("nothing was sent");
        };
        let text = m["message"]["content"].as_str().unwrap();
        assert!(text.contains(&format!("{slow} was modified")), "{text}");
        assert!(!text.contains(&same), "{text}");
        assert!(text.ends_with("hello"), "{text}");
        s.send_input("again", &[], SendOptions::default());
        let Ok(ToCli::Message(m)) = rx.try_recv() else {
            panic!("nothing was sent");
        };
        let text = m["message"]["content"].as_str().unwrap();
        assert!(text.contains(&format!("{same} was modified")), "{text}");
        assert!(!text.contains(&slow), "{text}");
    }

    /// GF919: of two clears of the to-dos, the one that reaches the database
    /// late doesn't put its older time back.
    #[test]
    fn the_last_clear_of_the_todos_is_the_one_saved() {
        let cwd = tempfile::tempdir().unwrap();
        let s = unstarted(&cwd);
        let saved = || sessions_db::get_session_state(&s.cwd, &s.id)["todosClearedAt"].as_i64();
        s.clear_todos(TodosClearReason::Manual);
        let first = s.with(|st| st.latest_todos_at) as i64;
        assert_eq!(saved(), Some(first));
        s.save_todos_cleared(3, first + 20);
        s.save_todos_cleared(2, first + 10);
        assert_eq!(saved(), Some(first + 20));
    }

    /// `backgroundTasks` before the query exists: `no active query` (the
    /// route's 503).
    #[tokio::test]
    async fn background_tasks_need_a_query() {
        test_home();
        test_config_dir();
        let cwd = tempfile::tempdir().unwrap();
        let s = Session::new(SessionOptions {
            cwd: Some(cwd.path().display().to_string()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            s.background_tasks(Some("toolu_1")).await,
            Err("no active query".to_owned())
        );
    }

    /// Replays the capture half of `tests/fixtures/tasks_golden.json`
    /// (rust/scripts/tasks-golden.mjs): the TS `captureTaskState` +
    /// `persistTask` over scripted wire events, `Date.now` pinned per step.
    /// After each step the stored tasks (by id) and the foreground-running /
    /// background counts match.
    #[test]
    fn tasks_golden_capture() {
        let fx: Value =
            serde_json::from_str(include_str!("../tests/fixtures/tasks_golden.json")).unwrap();
        assert_eq!(fx["maxInnerMessages"], MAX_INNER_MESSAGES);
        assert_eq!(fx["throttleMs"], TASK_PERSIST_THROTTLE_MS);
        let cwd = test_home().join("tasks-golden").display().to_string();
        for sc in fx["capture"].as_array().unwrap() {
            let name = sc["name"].as_str().unwrap();
            let sid = format!("golden-capture-{name}");
            let mut st = State {
                state_key: Some((cwd.clone(), sid.clone())),
                task_clock: Some(pinned_task_clock),
                ..todo_state()
            };
            for (i, step) in sc["steps"].as_array().unwrap().iter().enumerate() {
                TASK_CLOCK.with(|c| c.set(step["clock"].as_i64().unwrap()));
                let events: Vec<Value> = match step.get("burst") {
                    Some(b) => {
                        let parent = b["parent"].as_str().unwrap();
                        (0..b["count"].as_u64().unwrap())
                            .map(|n| {
                                json!({"type": "sdk", "at": n, "message":
                                    {"type": "assistant", "parent_tool_use_id": parent, "n": n}})
                            })
                            .collect()
                    }
                    None => step["events"].as_array().unwrap().clone(),
                };
                for ev in &events {
                    st.capture_task_state(ev);
                }
                let mut tasks = session_tasks_db::list_session_tasks(&cwd, &sid);
                tasks.sort_by(|a, b| a.task_id.cmp(&b.task_id));
                let got = Value::Array(tasks.iter().map(TaskEntry::to_json).collect());
                assert_eq!(
                    got.to_string(),
                    step["tasks"].to_string(),
                    "{name} step {i}"
                );
                assert_eq!(
                    st.status() == TurnStatus::Running,
                    step["active"] == true,
                    "{name} step {i}: active"
                );
                assert_eq!(
                    json!(st.background_tasks()),
                    step["background"],
                    "{name} step {i}: background"
                );
            }
        }
    }

    /// GF706: the chat's next process knows a task only from its closing
    /// notice, or starts it again under the same id.
    #[test]
    fn a_new_process_keeps_a_saved_task() {
        let cwd = test_home().join("tasks-again").display().to_string();
        let state = || State {
            state_key: Some((cwd.clone(), "tasks-again".into())),
            task_clock: Some(pinned_task_clock),
            ..todo_state()
        };
        let sys = |v: Value| {
            let mut m = v;
            m["type"] = json!("system");
            json!({"type": "sdk", "message": m})
        };
        let said = |parent: &str, n: usize| {
            json!({"type": "sdk", "at": n, "message":
                {"type": "assistant", "parent_tool_use_id": parent, "n": n}})
        };
        let saved = || session_tasks_db::session_task(&cwd, "tasks-again", "t1").unwrap();
        TASK_CLOCK.with(|c| c.set(1_000_000));
        let mut first = state();
        first.capture_task_state(&sys(json!({"subtype": "task_started", "task_id": "t1",
            "tool_use_id": "toolu_1", "description": "Look", "task_type": "local_agent"})));
        for n in 0..3 {
            TASK_CLOCK.with(|c| c.set(1_000_000 + 5_000 * (n as i64 + 1)));
            first.capture_task_state(&said("toolu_1", n));
        }
        let before = saved();
        assert_eq!(before.inner_messages.len(), 3);

        let mut second = state();
        second.capture_task_state(&sys(
            json!({"subtype": "task_notification", "task_id": "t1",
            "status": "stopped", "reason": "unfinished_at_resume"}),
        ));
        let after = saved();
        let want = TaskEntry {
            status: "stopped".into(),
            reason: Some("unfinished_at_resume".into()),
            ..before
        };
        assert_eq!(after, want);
        // A subagent that is done is in the database only, and what still
        // comes joins what is there.
        assert!(second.subagent_msgs.is_empty());
        let mut late = state();
        late.state_key = Some((cwd.clone(), "tasks-late".into()));
        let end = json!({"subtype": "task_notification", "task_id": "t1", "status": "completed"});
        late.capture_task_state(&sys(json!({"subtype": "task_started", "task_id": "t1",
            "tool_use_id": "toolu_1"})));
        late.capture_task_state(&said("toolu_1", 0));
        late.capture_task_state(&sys(end.clone()));
        assert!(late.subagent_msgs.is_empty());
        late.capture_task_state(&said("toolu_1", 1));
        assert_eq!(late.subagent_msgs["toolu_1"].len(), 2);
        late.capture_task_state(&sys(end.clone()));
        late.capture_task_state(&sys(end));
        assert!(late.subagent_msgs.is_empty());
        let all = session_tasks_db::session_task(&cwd, "tasks-late", "t1").unwrap();
        assert_eq!(all.inner_messages.len(), 2);

        let mut third = state();
        let started = json!({"subtype": "task_started", "task_id": "t1",
            "tool_use_id": "toolu_2", "run_id": "r2"});
        third.capture_task_state(&sys(started));
        TASK_CLOCK.with(|c| c.set(2_000_000));
        third.capture_task_state(&said("toolu_2", 3));
        // The end of the run before it, late.
        third.capture_task_state(&sys(
            json!({"subtype": "task_notification", "task_id": "t1",
            "status": "stopped", "run_id": "r1"}),
        ));
        // While it runs, its conversation is at hand; the old one isn't kept twice.
        assert_eq!(third.subagent_msgs.len(), 1);
        let again = saved();
        assert_eq!(again.status, "running");
        assert_eq!(again.tool_use_id.as_deref(), Some("toolu_2"));
        assert_eq!(again.description.as_deref(), Some("Look"));
        let said: Vec<_> = again
            .inner_messages
            .iter()
            .map(|m| m["at"].clone())
            .collect();
        assert_eq!(said, [0, 1, 2, 3]);
    }

    /// CC 2.1.348 — a `send_fresh_title` lookup that started before a `rename`
    /// must not revert the title or re-broadcast the old name; it echoes the
    /// current name to its subscriber. With no intervening rename, a moved
    /// title still adopts, bumps `title_seq`, and broadcasts.
    #[tokio::test]
    async fn fresh_title_lookup_racing_rename_does_not_revert() {
        test_home();
        test_config_dir();
        let cwd = tempfile::tempdir().unwrap();
        let s = Session::new(SessionOptions {
            cwd: Some(cwd.path().display().to_string()),
            ..Default::default()
        })
        .unwrap();

        let (obs_tx, mut obs_rx) = mpsc::unbounded_channel();
        let (sub_tx, mut sub_rx) = mpsc::unbounded_channel();
        s.with(|st| {
            st.title = Some("Old name".into());
            st.subs.push(Sub { id: 1, tx: obs_tx });
            st.subs.push(Sub {
                id: 2,
                tx: sub_tx.clone(),
            });
        });

        let drain_titles = |rx: &mut mpsc::UnboundedReceiver<Arc<Value>>| -> Vec<String> {
            let mut out = Vec::new();
            while let Ok(ev) = rx.try_recv() {
                if ev["type"] == "session_title"
                    && let Some(t) = ev["title"].as_str()
                {
                    out.push(t.to_owned());
                }
            }
            out
        };

        // Lookup snapshots `title_seq` before the rename; rename lands first.
        let seq = s.with(|st| st.title_seq);
        assert_eq!(s.rename("New name").await, Ok(None));
        assert_eq!(drain_titles(&mut obs_rx), vec!["New name"]);
        assert_eq!(drain_titles(&mut sub_rx), vec!["New name"]);

        // Stale lookup finishes with the old title: must not revert or
        // broadcast, and must echo the current title to its subscriber.
        s.apply_fresh_title(seq, Some("Old name".into()), 2, &sub_tx);
        assert_eq!(s.title().as_deref(), Some("New name"));
        assert!(drain_titles(&mut obs_rx).is_empty());
        assert_eq!(drain_titles(&mut sub_rx), vec!["New name"]);

        // With no rename in between, a newer title still moves `st.title`,
        // bumps `title_seq`, and broadcasts to all subscribers.
        let seq2 = s.with(|st| st.title_seq);
        s.apply_fresh_title(seq2, Some("Renamed in the TUI".into()), 2, &sub_tx);
        assert_eq!(s.title().as_deref(), Some("Renamed in the TUI"));
        assert!(s.with(|st| st.title_seq) > seq2);
        assert_eq!(drain_titles(&mut obs_rx), vec!["Renamed in the TUI"]);
        assert_eq!(drain_titles(&mut sub_rx), vec!["Renamed in the TUI"]);
    }

    /// CC 2.1.348 — two concurrent `send_fresh_title` lookups: once the first
    /// adopts a moved title and bumps `title_seq`, the slower second lookup
    /// with an older title is ignored and echoes the newer title instead.
    #[tokio::test]
    async fn concurrent_fresh_title_lookups_ignore_stale() {
        test_home();
        test_config_dir();
        let cwd = tempfile::tempdir().unwrap();
        let s = Session::new(SessionOptions {
            cwd: Some(cwd.path().display().to_string()),
            ..Default::default()
        })
        .unwrap();

        let (sub1_tx, mut sub1_rx) = mpsc::unbounded_channel();
        let (sub2_tx, mut sub2_rx) = mpsc::unbounded_channel();
        s.with(|st| {
            st.title = Some("Initial".into());
            st.subs.push(Sub {
                id: 1,
                tx: sub1_tx.clone(),
            });
            st.subs.push(Sub {
                id: 2,
                tx: sub2_tx.clone(),
            });
        });

        let seq = s.with(|st| st.title_seq);
        s.apply_fresh_title(seq, Some("Newer TUI title".into()), 1, &sub1_tx);
        assert_eq!(s.title().as_deref(), Some("Newer TUI title"));
        let _ = sub1_rx.try_recv();
        let _ = sub2_rx.try_recv();

        // Slower lookup from the same `seq` arrives with a stale title.
        s.apply_fresh_title(seq, Some("Stale TUI title".into()), 2, &sub2_tx);
        assert_eq!(s.title().as_deref(), Some("Newer TUI title"));
        assert!(
            sub1_rx.try_recv().is_err(),
            "stale lookup must not broadcast"
        );
        assert_eq!(
            *sub2_rx.try_recv().unwrap(),
            json!({"type": "session_title", "title": "Newer TUI title"})
        );
    }

    /// CC 2.1.348 — a start-up title load (resumed or fresh) that began before
    /// a `rename` must not overwrite the newer title or `pending_title_mirror`.
    #[tokio::test]
    async fn start_title_load_racing_rename_is_ignored() {
        test_home();
        test_config_dir();
        let cwd = tempfile::tempdir().unwrap();
        let s = Session::new(SessionOptions {
            cwd: Some(cwd.path().display().to_string()),
            ..Default::default()
        })
        .unwrap();

        let seq = s.with(|st| st.title_seq);
        assert_eq!(s.rename("User rename").await, Ok(None));

        // Stale resumed start-up load.
        s.apply_start_title(seq, "Old resumed title".into(), Some("resumed-id"));
        assert_eq!(s.title().as_deref(), Some("User rename"));
        assert_eq!(s.pending_title_mirror().as_deref(), Some("User rename"));

        // Stale fresh start-up load (would also seed `pending_title_mirror`).
        s.apply_start_title(seq, "Old fresh title".into(), None);
        assert_eq!(s.title().as_deref(), Some("User rename"));
        assert_eq!(s.pending_title_mirror().as_deref(), Some("User rename"));

        // Non-stale load still applies normally.
        let current_seq = s.with(|st| st.title_seq);
        s.apply_start_title(current_seq, "Freshly loaded".into(), None);
        assert_eq!(s.title().as_deref(), Some("Freshly loaded"));
        assert_eq!(s.pending_title_mirror().as_deref(), Some("Freshly loaded"));
    }
}
