//! The live connection to one `claude` process — the Rust counterpart of the
//! TS SDK's `Query` + `ProcessTransport`.
//!
//! Wire protocol (newline-delimited JSON on stdin/stdout):
//!
//! * host → CLI: `{type:"user", message, parent_tool_use_id, session_id, uuid}`
//!   prompts, and `{type:"control_request", request_id, request:{subtype,..}}`.
//! * CLI → host: SDK messages (`system`/`assistant`/`user`/`result`/
//!   `stream_event`/...), `control_response` answers to our requests,
//!   `control_request`s of its own (`can_use_tool`, `hook_callback`,
//!   `mcp_message`, `elicitation`, ...), `control_cancel_request`, and
//!   `keep_alive`.
//!
//! The `initialize` control request is written before `spawn` returns, so
//! every later write (including the first prompt) is ordered after it — the
//! same guarantee `streamInput` gets by awaiting `initializeWritten`. Its
//! reply may list prompts the CLI is still waiting on
//! (`pending_permission_requests` / `pending_user_dialog_requests`); those
//! are redelivered as if they had just arrived.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::binary;
use crate::error::{AgentError, ErrorResult};
use crate::folder;
use crate::hooks::HookCallback;
use crate::js;
use crate::mcp::SdkMcpServer;
use crate::options::{McpServerConfig, Options};
use crate::permission::{CanUseTool, ElicitationRequest, OnElicitation, ToolPermissionContext};
use crate::stream::{self, LineSplitter, Utf8Decoder};

/// How long the SDK's `ProcessTransport.close()` lets the CLI exit on its
/// own after ending its stdin before it sends SIGTERM (`D9e`). Also how long
/// its cleanup waits for the exit (`Promise.race` with 2000 ms).
const CLOSE_GRACE: Duration = Duration::from_secs(2);
/// SIGTERM → SIGKILL in `ProcessTransport.close()` (its literal `5000`).
const KILL_GRACE: Duration = Duration::from_secs(5);
/// SIGTERM → SIGKILL once the host is exiting ([`begin_exit`]). Rust only:
/// the SDK's exit hook sends SIGTERM, and its process is gone right after.
const EXIT_KILL_GRACE: Duration = Duration::from_secs(2);

/// Held across each CLI's fork and exec ([`Query::spawn`]): one at a time,
/// as Node's spawns (one thread, and on macOS `posix_spawn` with
/// `POSIX_SPAWN_CLOEXEC_DEFAULT`). Until a child execs it holds a copy of
/// every descriptor the host had at the fork, close-on-exec or not, and
/// while a spawn runs the host holds the new CLI's ends of its pipes. So a
/// CLI forked while another was being spawned held that one's stdin read
/// end for as long as its own `pre_exec` and exec took (longer under load):
/// a CLI that had closed its stdin still had a reader, the host's next
/// write went into the pipe instead of failing, and the write that should
/// have found the transport not ready was the first to fail
/// (`cleanup_golden`'s `cli_closed_stdin`). After a spawn returns, the host
/// keeps only its own ends, which the next child can't use to hold a pipe
/// open for reading. An async lock: spawns that wait don't block a worker.
/// `spawn()` returns only once the child has entered its folder, so the
/// folder is asked before the lock is taken: one that doesn't answer must
/// not hold up every other start (GF937).
static SPAWN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The [`EXIT_KILL_GRACE`] a host asked for ([`begin_exit_within`]).
static EXIT_GRACE: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();

/// How long [`QueryHandle::close`] waits for a stuck stdin once the host is
/// exiting.
const EXIT_STDIN: Duration = Duration::from_millis(200);

/// The pids of the CLIs that run, for the host's exit.
static LIVE: Mutex<std::collections::BTreeSet<u32>> = Mutex::new(std::collections::BTreeSet::new());

fn live() -> std::sync::MutexGuard<'static, std::collections::BTreeSet<u32>> {
    LIVE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A CLI's entry in [`LIVE`]. It goes with the child, also when a start is
/// cancelled halfway: a pid left there would be signalled at the exit, when
/// another process may have it.
struct Live(Option<u32>);

impl Live {
    fn new(pid: Option<u32>) -> Live {
        live().extend(pid);
        Live(pid)
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            live().remove(&pid);
        }
    }
}

/// Cancelled by [`end_rest`].
static END_REST: std::sync::LazyLock<CancellationToken> =
    std::sync::LazyLock::new(CancellationToken::new);

/// Cancelled by [`begin_exit`].
static EXITING: std::sync::LazyLock<CancellationToken> =
    std::sync::LazyLock::new(CancellationToken::new);

/// The host process is exiting (the server got SIGINT or SIGTERM). The SDK
/// SIGTERMs every CLI it still tracks as Node exits (`process.on("exit")` →
/// `killAll()`), so a TS host doesn't wait out the close grace either. From
/// here on, every CLI being closed, including one already in its
/// [`CLOSE_GRACE`], gets SIGTERM at once and SIGKILL [`EXIT_KILL_GRACE`]
/// later, so the server's shutdown can wait for each CLI without waiting
/// out the 2 s + 5 s. A query nobody has closed is left alone: a session's
/// CLI must not die before the session aborts it. It can't be undone.
pub fn begin_exit() {
    EXITING.cancel();
}

/// [`begin_exit`], with `grace` between SIGTERM and SIGKILL. A `SessionEnd`
/// hook runs in that time (GF739).
pub fn begin_exit_within(grace: Duration) {
    let _ = EXIT_GRACE.set(grace);
    begin_exit();
}

/// Closes every CLI still running, whoever started it, and those that start
/// after this. For a host that has begun its exit and ended its sessions: one
/// whose CLI goes first would start another.
pub fn end_rest() {
    END_REST.cancel();
}

/// Until no CLI is left.
pub async fn all_gone() {
    while !live().is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Ends the process without its exit handlers, which could wait for a thread
/// that is stuck.
pub fn exit_now(code: i32) -> ! {
    #[cfg(unix)]
    // SAFETY: `_exit` touches nothing of ours.
    unsafe {
        libc::_exit(code)
    }
    #[cfg(not(unix))]
    std::process::exit(code)
}

/// SIGKILL to every CLI still running. It needs no runtime and doesn't wait.
pub fn kill_left() {
    for pid in live().iter() {
        #[cfg(unix)]
        // SAFETY: plain kill(2) on a child of ours that wasn't reaped.
        unsafe {
            libc::kill(*pid as libc::pid_t, libc::SIGKILL);
        }
        #[cfg(not(unix))]
        let _ = pid;
    }
}

/// What `getProcessExitError` adds after "Claude Code process exited with
/// code N" when external MCP servers went in `initialize` and the CLI's
/// stderr says it doesn't know `--await-initialize` (SDK 0.3.352).
const AWAIT_INITIALIZE_HINT: &str = ". This SDK sends MCP servers over stdin by default \
    (--await-initialize), which needs Claude Code 2.1.326 or newer: update the Claude Code you \
    start, or set mcpServersDelivery: 'argv', which puts the servers' env and headers on its \
    command line";

/// How long after the exit the SDK waits for stderr to close before it
/// reports the exit (`vVe`). Stderr arriving later is ignored.
const STDERR_DRAIN_GRACE: Duration = Duration::from_millis(200);
/// The run-end ceiling when `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS` doesn't
/// parse to a non-negative number (`O_`).
const RUN_END_CEILING_DEFAULT_MS: f64 = 600_000.0;
/// `setTimeout`'s maximum delay (`Yh`), which the ceiling is clamped to.
const TIMEOUT_MAX_MS: f64 = 2_147_483_647.0;

/// The run-end ceiling the SDK derives from the CLI env's
/// `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS` (`V4`): the parsed value when it's
/// finite and non-negative, else 600000. `0` disables the ceiling.
pub fn run_end_ceiling_ms(raw: Option<&str>) -> f64 {
    let x = js::env_int(raw);
    if x.is_finite() && x >= 0.0 {
        x
    } else {
        RUN_END_CEILING_DEFAULT_MS
    }
}

type ControlReply = Result<Value, AgentError>;

/// Options of [`QueryHandle::submit_feedback`] (the TS `submitFeedback`
/// second argument). `None` fields are left out of the request.
#[derive(Clone, Debug, Default)]
pub struct FeedbackOptions {
    pub surface: Option<String>,
    pub draft_id: Option<String>,
    /// `type` on the wire.
    pub kind: Option<String>,
    pub title: Option<String>,
    pub area: Option<String>,
    pub attach_transcript: Option<bool>,
    pub save_locally: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitInfo {
    Code(i32),
    Signal(i32),
    Unknown,
}

struct Callbacks {
    can_use_tool: Option<Arc<dyn CanUseTool>>,
    on_elicitation: Option<Arc<dyn OnElicitation>>,
    hooks: HashMap<String, Arc<dyn HookCallback>>,
    /// In-process MCP servers, by name. Mutable: `set_mcp_servers` connects
    /// and disconnects them like the TS `Query.sdkMcpServers` map. Never
    /// held across an `.await`.
    sdk_mcp: Mutex<IndexMap<String, Arc<dyn SdkMcpServer>>>,
}

/// `lastErrorResult` (SDK 0.3.352): a `result`'s error text, and for a
/// `success` result its `api_error` / `api_error_code` (`None` when absent,
/// as for any other subtype).
#[derive(Clone)]
struct LastErrorResult {
    text: Value,
    api_error: Option<Value>,
    api_error_code: Option<Value>,
}

/// The SDK's `readMessages` bookkeeping. First the run-end tracking
/// (`runEnded`, `resultReceived`, `sessionState` and the ceiling timer): for
/// a single-turn query, ending the run closes stdin, which is how a
/// string-prompt `query()` finishes. Then what an exit error is replaced
/// with and what's set on the error the query ends with, and the latest
/// command list.
#[derive(Default)]
struct RunState {
    single_user_turn: bool,
    run_ended: bool,
    result_received: bool,
    /// The last `session_state_changed` state; `None` until one arrives (or
    /// when it had no `state`), the SDK's `undefined`.
    session_state: Option<Value>,
    /// Bumped by every arm / clear, so a timer armed earlier is stale.
    ceiling_gen: u64,
    /// `lastErrorResult`: the last `result`'s error, when its text was
    /// JS-truthy. Most later messages clear it.
    last_error_result: Option<LastErrorResult>,
    /// `lastStartupFailureReason`: the last `result`'s string
    /// `startup_failure_reason`, when it was an error. Cleared with
    /// `last_error_result`.
    startup_failure_reason: Option<String>,
    /// `lastStartupFailureLabelLength`: the last `result`'s
    /// `startup_failure_label_length`, any value. Cleared with
    /// `last_error_result`.
    startup_failure_label_length: Option<Value>,
    /// `resumeFailed`: the last `result` had `resume_failed: true`. Only the
    /// next result changes it.
    resume_failed: bool,
    /// `sessionStopped` (0.3.358): the last `result` had `session_stopped:
    /// true`. Only the next result changes it.
    session_stopped: bool,
    /// `modelLessTurnEnded`: the last `result` was a turn that never reached
    /// the model (`success`, `num_turns: 0`, empty `result`), e.g. a local
    /// slash command after a failed turn.
    model_less_turn_ended: bool,
    /// `errorBeforeModelLessTurns`: the error from before a run of
    /// model-less turns, which still explains a later exit.
    error_before_model_less_turns: Option<LastErrorResult>,
    /// `latestCommands`: the last `system/commands_changed` list, which
    /// `supportedCommands()` prefers over the `initialize` one.
    latest_commands: Option<Value>,
    /// The agents of the last `reload_plugins` that took effect. The SDK's
    /// `supportedAgents()` stays at the `initialize` ones (GF685).
    latest_agents: Option<Value>,
}

/// Why `initialize` has no response.
#[derive(Clone, Debug)]
enum InitFailure {
    /// The host closed the query before `initialize` was written.
    Aborted,
    /// Still unanswered when the aborted query's CLI exited.
    AbortedByUser,
    /// The error reply, the cleanup's cause, or the host's refusal of the
    /// reply, as the SDK's `initialization` rejects with it.
    Failed(Arc<AgentError>),
}

/// The SDK's `promptHold` (0.3.352), armed when the `initialize` request
/// carries launch fields (`sendsLaunchFields()`: here only the external
/// `mcpServers` of `mcpServersDelivery: "initialize"`). Until the reply has
/// been accepted, prompts and host control requests other than
/// `initialize` / `get_binary_version` queue up instead of being written;
/// they're written in order once it is, and never if it isn't (the query is
/// then cleaned up with the reason).
enum Hold {
    /// No hold, or released: writes go straight out.
    Off,
    /// Waiting for the `initialize` reply.
    Held(Vec<HeldWrite>),
}

/// A write queued behind the [`Hold`].
struct HeldWrite {
    value: Value,
    /// A prompt: the run state is reset when it's written
    /// (`writeStreamMessage`).
    prompt: bool,
    /// A control request's id: a failed write fails its waiter.
    request_id: Option<String>,
}

/// `interrupt()`'s options (SDK 0.3.352).
#[derive(Clone, Debug, Default)]
pub struct InterruptOptions {
    /// `cancel_queued: true`: cancel the async messages that would survive.
    pub cancel_queued: bool,
    /// `cancel_loop_wakeups: true` (CC 2.1.346): also cancel pending
    /// self-paced `/loop` wake-ups. Only a user's Stop should set it.
    pub cancel_loop_wakeups: bool,
    /// `interruptedBy`: who stopped the turn, written as the control
    /// request envelope's `interrupted_by` (beside `request`, not in it).
    pub interrupted_by: Option<Value>,
}

/// An interrupt the CLI has been sent and hasn't answered yet.
pub struct SentInterrupt {
    id: String,
    rx: oneshot::Receiver<ControlReply>,
}

/// The interrupt receipt `interrupt()` resolves with: `None` unless the
/// reply's `still_queued` is an array (older CLIs).
#[derive(Clone, Debug, PartialEq)]
pub struct InterruptReceipt {
    /// `still_queued`'s strings.
    pub still_queued: Vec<String>,
    /// `cancelled`'s strings, when it's an array.
    pub cancelled: Option<Vec<String>>,
    /// `cancelled_loop_wakeups`, when it's a number (kept as sent).
    pub cancelled_loop_wakeups: Option<Value>,
}

impl InterruptReceipt {
    /// The receipt as the SDK resolves it, in its key order.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("still_queued".into(), json!(self.still_queued));
        if let Some(c) = &self.cancelled {
            m.insert("cancelled".into(), json!(c));
        }
        if let Some(n) = &self.cancelled_loop_wakeups {
            m.insert("cancelled_loop_wakeups".into(), n.clone());
        }
        Value::Object(m)
    }
}

/// The modes `setPermissionMode()` resolves with (`Jdt`); a reply naming
/// another one resolves to `undefined`.
const PERMISSION_MODES: [&str; 6] = [
    "default",
    "acceptEdits",
    "bypassPermissions",
    "plan",
    "dontAsk",
    "auto",
];

/// Host control requests the [`Hold`] never queues (`Vdt`).
const NOT_HELD: [&str; 2] = ["initialize", "get_binary_version"];

/// A host→CLI control request waiting for its `control_response`.
struct Waiter {
    tx: oneshot::Sender<ControlReply>,
    /// `subtype === "initialize"`: only that reply's `pending_*` prompts
    /// are redelivered.
    initialize: bool,
}

struct Shared {
    stdin: tokio::sync::Mutex<Option<ChildStdin>>,
    pending: Mutex<HashMap<String, Waiter>>,
    /// The SDK's `cancelControllers`: CLI→host requests being handled, each
    /// with the generation that registered it (see `next_inflight`).
    inflight: Mutex<HashMap<String, (u64, CancellationToken)>>,
    /// Tells one registration of a request id from another, so a handler
    /// only unregisters its own: after a `control_cancel_request` the same
    /// id may be delivered (and registered) again.
    next_inflight: AtomicU64,
    callbacks: Callbacks,
    /// The `initialize` outcome, once the init task has it. It always gets
    /// one: the reply, a waiter failed when stdout closed, or the close.
    init: watch::Sender<Option<Result<Value, InitFailure>>>,
    /// The CLI answered `initialize`. Set where the answer is read, so it is
    /// there before anything the CLI says or does after it; `init` gets the
    /// answer from another task, maybe only after the CLI's end.
    initialized: std::sync::atomic::AtomicBool,
    exit: watch::Receiver<Option<ExitInfo>>,
    /// Cancelled once the host aborts (`close()`) or the reader ends.
    /// In-flight CLI→host callbacks are its children.
    closed: CancellationToken,
    /// Cancelled once the host aborts: the SDK's `abortController`.
    aborted: CancellationToken,
    /// Cancelled when the close timer SIGTERMs the CLI (on Windows, when it
    /// kills it). For an aborted query the SDK then forwards the abort to
    /// the spawn's `signal`: the reader stops reading lines, and since SDK
    /// 0.3.352 it waits for the exit and ends with "Claude Code process
    /// aborted by user" (0.3.327 ended at once). (After a throw, the only
    /// close that isn't an abort, the reader has already stopped.)
    forwarded_abort: CancellationToken,
    /// The error the reader threw, held back from the stream until the
    /// cleanup is done (see the reader task).
    thrown: Mutex<Option<AgentError>>,
    /// `cleanupPerformed`: the reader ended and failed every waiter. Set
    /// under the `pending` lock, so a request either fails up front or is
    /// among the waiters the cleanup fails.
    cleaned_up: std::sync::atomic::AtomicBool,
    /// A write to stdin failed: like Node's stdin `error` event, it marks
    /// the transport not `ready`.
    write_failed: std::sync::atomic::AtomicBool,
    /// Cancelled once the launch writes are out: `initialize`, and a
    /// [`Query::spawn_prompt`]'s prompt. The SDK makes them in the same tick
    /// as the spawn, before Node can report an exit, a failed write or the
    /// end of stdout, so even a CLI that dies at once takes them, and the
    /// query then ends with the exit's error. Until then
    /// [`QueryHandle::check_writable`] ignores all three, and the reader's
    /// cleanup waits.
    launched: CancellationToken,
    /// Tells the waiter task to terminate the child.
    kill: CancellationToken,
    /// With `kill`: skip the close grace (`closeNow`, SDK 0.3.352): SIGTERM
    /// at once, SIGKILL [`KILL_GRACE`] later.
    kill_now: CancellationToken,
    /// The SDK's `promptHold`.
    hold: Mutex<Hold>,
    /// `cleanupCause` of a cleanup the host started with a cause (SDK
    /// 0.3.352: a failed `initialize` behind the hold, or a refusal): the
    /// stream ends with it whatever the reader then ends with, and stdout
    /// lines after it aren't yielded.
    cleanup_cause: Mutex<Option<AgentError>>,
    /// `initConfig.mcpServers !== undefined`: external MCP servers went in
    /// the `initialize` request.
    mcp_via_initialize: bool,
    stderr_tail: Mutex<String>,
    /// Cancelled once the stderr reader hits EOF.
    stderr_done: CancellationToken,
    /// Set once the exit is reported. Later stderr is ignored.
    stderr_cutoff: std::sync::atomic::AtomicBool,
    next_id: AtomicU64,
    pid: Option<u32>,
    run: Mutex<RunState>,
    /// `runEndCeilingMs`.
    run_end_ceiling_ms: f64,
    /// `options.hooks` had any event key (even with no matchers): one of the
    /// SDK's bidirectional needs.
    hooks_configured: bool,
    verbatim_prompts: bool,
}

/// Cloneable handle for writing prompts / control requests while another
/// task drains the message stream.
#[derive(Clone)]
pub struct QueryHandle {
    shared: Arc<Shared>,
}

/// Whether the CLI held a `reload_plugins` back, for what it would do to the
/// prompt cache: nothing changed.
pub fn is_held(reply: &Value) -> bool {
    reply.get("held") == Some(&json!(true))
}

/// Which query a handle drives, for identity checks (`===` on a TS
/// `Query`): equal for handles of one query, distinct across queries. It
/// doesn't own the query, so holding one never keeps the CLI's stdin open.
#[derive(Clone)]
pub struct QueryId(std::sync::Weak<Shared>);

impl PartialEq for QueryId {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Weak::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for QueryId {}

impl std::fmt::Debug for QueryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "QueryId({:p})", self.0.as_ptr())
    }
}

/// A running query: a [`QueryHandle`] plus the stream of non-control
/// messages the CLI emits.
pub struct Query {
    handle: QueryHandle,
    messages: mpsc::UnboundedReceiver<Result<Value, AgentError>>,
}

impl Query {
    /// Spawn the CLI and send `initialize`; prompts are streamed with
    /// [`QueryHandle::send_user_message`] (the SDK's `AsyncIterable` prompt).
    pub async fn spawn(options: Options) -> Result<Query, AgentError> {
        let (q, _launching) = Self::spawn_inner(options, false).await?;
        Ok(q)
    }

    /// The SDK's single-turn mode, `query({prompt: "<string>"})`: spawn,
    /// write `prompt` as the one user message, and close stdin once the run
    /// ends, so the CLI exits and the stream ends on its own. The run ends
    /// at a `result` when the session state is unknown or `idle`, or nothing
    /// needs the control channel (no `can_use_tool`, `on_elicitation`, hooks
    /// or SDK MCP servers); otherwise at `session_state_changed: idle`, or
    /// [`run_end_ceiling_ms`] after the result with no idle.
    pub async fn spawn_prompt(prompt: &str, options: Options) -> Result<Query, AgentError> {
        // The prompt is a launch write too: `_launching` ends after it.
        let (q, _launching) = Self::spawn_inner(options, true).await?;
        let mut msg = json!({
            "type": "user",
            "session_id": "",
            "message": {"role": "user", "content": [{"type": "text", "text": prompt}]},
            "parent_tool_use_id": null,
        });
        if q.handle.shared.verbatim_prompts {
            msg["client_composed"] = json!(true);
        }
        if let Err(e) = q.handle.write_held(msg, true, None).await {
            // The SDK aborts the query when this write fails.
            q.handle.close().await;
            return Err(e);
        }
        Ok(q)
    }

    /// The query with `initialize` written, and the guard that ends its
    /// launch ([`Shared::launched`]) when dropped, a cancelled spawn's too.
    async fn spawn_inner(
        options: Options,
        single_user_turn: bool,
    ) -> Result<(Query, DropGuard), AgentError> {
        let args = options.to_args()?;
        let env = options.to_env();
        let run_end_ceiling_ms = run_end_ceiling_ms(
            env.get("CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS")
                .map(String::as_str),
        );
        // `if (!path)`: an empty path takes the lookup too.
        let exe = match &options.path_to_claude_code_executable {
            Some(p) if !options.uses_bundled_executable() => p.clone(),
            _ => binary::locate().ok_or_else(|| AgentError::BinaryNotFound {
                platform: binary::node_platform(std::env::consts::OS).to_owned(),
                arch: binary::node_arch(std::env::consts::ARCH).to_owned(),
            })?,
        };
        // `wVe`: a JS entry runs through its interpreter. `executableArgs`
        // come first either way.
        let native = binary::is_native(&exe);
        let program: std::ffi::OsString = if native {
            exe.clone().into()
        } else {
            options.executable.as_deref().unwrap_or("node").into()
        };

        let mut cmd = Command::new(&program);
        cmd.args(&options.executable_args);
        if !native {
            cmd.arg(&exe);
        }
        cmd.args(&args)
            .env_clear()
            .envs(&env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = &options.cwd {
            cmd.current_dir(cwd);
        }
        #[cfg(unix)]
        {
            prepare_fork();
            // SAFETY: the closure only makes system calls (`close_range`
            // on Linux, `proc_pidinfo` on macOS, `getrlimit`, `fcntl`,
            // `close`): no allocation, no
            // locks.
            unsafe {
                cmd.pre_exec(close_leaked_fds);
            }
        }
        // Node's `windowsHide`: no console window for the CLI.
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        tracing::debug!(exe = %exe.display(), args = ?args, "Spawning Claude Code");
        // Node passes an empty cwd as none.
        let folder = options.cwd.as_deref().filter(|c| !c.as_os_str().is_empty());
        let ready = match folder {
            Some(dir) => folder::ready_for_spawn(dir, folder::ANSWER).await,
            None => Ok(()),
        };
        let spawned = match ready {
            Ok(()) => {
                let _one = SPAWN.lock().await;
                if let Some(dir) = folder {
                    folder::test_hang(dir);
                }
                cmd.spawn()
            }
            Err(silent) => Err(silent),
        };
        let mut child: Child = spawned.map_err(|source| AgentError::Spawn {
            message: binary::launch_error_message(
                &source,
                &exe,
                &program,
                native,
                options.cwd.as_deref(),
            ),
            path: program.to_string_lossy().into_owned(),
            source,
        })?;
        let pid = child.id();
        let running = Live::new(pid);
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");

        // Assign hook callback ids the way buildInitializeRequest does:
        // `hook_<n>` counting across every matcher of every event.
        let mut hooks = HashMap::new();
        let mut hooks_payload = Map::new();
        let mut n = 0u64;
        for (event, matchers) in &options.hooks {
            if matchers.is_empty() {
                continue;
            }
            let mut entries = Vec::new();
            for m in matchers {
                let mut ids = Vec::new();
                for h in &m.hooks {
                    let id = format!("hook_{n}");
                    n += 1;
                    hooks.insert(id.clone(), h.clone());
                    ids.push(Value::String(id));
                }
                let mut e = Map::new();
                if let Some(matcher) = &m.matcher {
                    e.insert("matcher".into(), json!(matcher));
                }
                e.insert("hookCallbackIds".into(), Value::Array(ids));
                if let Some(t) = m.timeout {
                    e.insert("timeout".into(), json!(t));
                }
                if m.block_on_failure {
                    e.insert("onFailure".into(), json!("block"));
                }
                entries.push(Value::Object(e));
            }
            hooks_payload.insert(event.clone(), Value::Array(entries));
        }
        // In-process servers are handshaken before `initialize` so the CLI
        // can skip its own round trips. Gated on the PARENT's env, like the
        // SDK (`process.env`, not `options.env`).
        let manifests = if crate::mcp::env_flag_truthy(
            std::env::var("CLAUDE_AGENT_SDK_DISABLE_MCP_MANIFESTS")
                .ok()
                .as_deref(),
        ) {
            None
        } else {
            crate::mcp::capture_manifests(&options.sdk_mcp_servers()).await
        };
        let init_request = options.initialize_request(
            (!hooks_payload.is_empty()).then(|| Value::Object(hooks_payload)),
            manifests,
        );

        let (exit_tx, exit_rx) = watch::channel(None);
        let (init_tx, _) = watch::channel(None);
        let kill = CancellationToken::new();
        let kill_now = CancellationToken::new();
        let mcp_via_initialize = options.mcp_servers_via_initialize();
        let shared = Arc::new(Shared {
            stdin: tokio::sync::Mutex::new(stdin),
            pending: Mutex::new(HashMap::new()),
            inflight: Mutex::new(HashMap::new()),
            next_inflight: AtomicU64::new(0),
            callbacks: Callbacks {
                can_use_tool: options.can_use_tool.clone(),
                on_elicitation: options.on_elicitation.clone(),
                hooks,
                sdk_mcp: Mutex::new(options.sdk_mcp_servers()),
            },
            init: init_tx,
            initialized: std::sync::atomic::AtomicBool::new(false),
            exit: exit_rx,
            closed: CancellationToken::new(),
            aborted: CancellationToken::new(),
            forwarded_abort: CancellationToken::new(),
            thrown: Mutex::new(None),
            cleaned_up: std::sync::atomic::AtomicBool::new(false),
            write_failed: std::sync::atomic::AtomicBool::new(false),
            launched: CancellationToken::new(),
            kill: kill.clone(),
            kill_now: kill_now.clone(),
            hold: Mutex::new(if mcp_via_initialize {
                Hold::Held(Vec::new())
            } else {
                Hold::Off
            }),
            cleanup_cause: Mutex::new(None),
            mcp_via_initialize,
            stderr_tail: Mutex::new(String::new()),
            stderr_done: CancellationToken::new(),
            stderr_cutoff: std::sync::atomic::AtomicBool::new(false),
            next_id: AtomicU64::new(0),
            pid,
            run: Mutex::new(RunState {
                single_user_turn,
                ..RunState::default()
            }),
            run_end_ceiling_ms,
            hooks_configured: !options.hooks.is_empty(),
            verbatim_prompts: options.verbatim_prompts,
        });

        let launching = shared.launched.clone().drop_guard();

        // Waiter: owns the Child, and ends it once stdin is ended for good
        // (`kill`). It holds tokens only, never `Shared`, so dropping every
        // handle still closes stdin.
        let forward = shared.forwarded_abort.clone();
        tokio::spawn(async move {
            let status = tokio::select! {
                biased;
                s = child.wait() => s,
                _ = kill.cancelled() => close_child(&mut child, &forward, &kill_now).await,
                _ = END_REST.cancelled() => close_child(&mut child, &forward, &kill_now).await,
            };
            drop(running);
            let info = match status {
                Ok(s) => exit_info(&s),
                Err(_) => ExitInfo::Unknown,
            };
            let _ = exit_tx.send(Some(info));
        });

        // stderr: decode like Node, keep a bounded tail, and hand each
        // decoded chunk to the optional callback.
        {
            let shared = shared.clone();
            let cb = options.stderr.clone();
            tokio::spawn(async move {
                let _done = shared.stderr_done.clone().drop_guard();
                let mut stderr = stderr;
                let mut decoder = Utf8Decoder::default();
                let mut buf = vec![0u8; 8192];
                loop {
                    let n = match stderr.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    if shared.stderr_cutoff.load(Ordering::Acquire) {
                        return;
                    }
                    let text = decoder.write(&buf[..n]);
                    if let Some(cb) = &cb {
                        cb(&text);
                    }
                    stream::push_stderr(&mut shared.stderr_tail.lock().unwrap(), &text);
                }
                stream::push_stderr(&mut shared.stderr_tail.lock().unwrap(), decoder.end());
            });
        }

        let (tx, rx) = mpsc::unbounded_channel();
        let handle = QueryHandle {
            shared: shared.clone(),
        };

        // stdout reader / demultiplexer.
        {
            let handle = handle.clone();
            let (after, ends) = (handle.clone(), tx.clone());
            let read = async move {
                let mut stdout = stdout;
                let mut lines = LineSplitter::default();
                let mut buf = vec![0u8; 64 * 1024];
                // Set once a line makes the SDK's reader throw: the lines
                // after it are never read.
                let threw = std::sync::atomic::AtomicBool::new(false);
                let mut dispatch = |line: String| {
                    if !threw.load(Ordering::Relaxed) && !handle.dispatch_line(&line, &tx) {
                        threw.store(true, Ordering::Relaxed);
                    }
                };
                let forwarded = handle.shared.forwarded_abort.clone();
                let read_error = loop {
                    let read = tokio::select! {
                        biased;
                        // Lines already read are dispatched; the SDK's line
                        // reader is closed in the same tick as the forward.
                        _ = forwarded.cancelled() => break None,
                        r = stdout.read(&mut buf) => r,
                    };
                    match read {
                        Ok(0) => {
                            lines.finish();
                            break None;
                        }
                        Ok(n) => {
                            lines.push(&buf[..n], &mut dispatch);
                            if threw.load(Ordering::Relaxed) {
                                break None;
                            }
                        }
                        Err(e) => break Some(e),
                    }
                };
                handle.shared.launched.cancelled().await;
                if threw.load(Ordering::Relaxed) {
                    // The rest of `cleanup(e)`: `transport.close()` ends
                    // stdin and arms the close timer. The host's stream
                    // (`readSdkMessages`) awaits the cleanup in its
                    // `finally`, so the error reaches it once the CLI exited
                    // or after `CLOSE_GRACE`.
                    handle.end_input().await;
                    handle.shared.kill.cancel();
                    let _ = tokio::time::timeout(CLOSE_GRACE, handle.wait_exit()).await;
                    let thrown = handle.shared.thrown.lock().unwrap().take();
                    handle.end_stream(&tx, thrown);
                } else if forwarded.is_cancelled() {
                    // SDK 0.3.352: the spawn's `AbortError` no longer sets
                    // the exit error, so `readMessages` goes on to
                    // `waitForExit()`, which rejects at the exit with the
                    // exit handler's error: the abort's, or after a
                    // `closeNow` the SDK's own end (`sdkEndError`), which
                    // the refusal that caused it masks.
                    handle.wait_exit().await;
                    handle.finish_cleanup(&tx, Some(AgentError::AbortedByUser));
                } else {
                    handle.on_stdout_closed(&tx, read_error).await;
                }
            };
            tokio::spawn(async move {
                if AssertUnwindSafe(read).catch_unwind().await.is_err() {
                    // Nobody reads the CLI any more: it ends, and so does
                    // everyone who waits for it.
                    after.finish_cleanup(&ends, Some(internal_error()));
                    after.shared.kill.cancel();
                }
            });
        }

        // initialize — written now, answered asynchronously.
        let init_handle = handle.clone();
        let (id, reply) = handle.write_control_request(init_request, None).await?;
        let after = handle.clone();
        let answer = async move {
            // Unanswered when stdout closed: `on_stdout_closed` fails the
            // waiter with the cleanup's cause, as for any request. (Deciding
            // there instead would race this task picking up a response that
            // did arrive.)
            let res = match init_handle.await_reply(&id, reply).await {
                Ok(resp) => match init_handle.check_initialize(&resp) {
                    Ok(()) => Ok(resp),
                    Err(refusal) => {
                        // `throw this.cleanup(l, {refused: true}), l`: the
                        // cleanup runs before `initialization` rejects.
                        init_handle.cleanup_with(refusal.duplicate(), true).await;
                        Err(refusal)
                    }
                },
                Err(e) => Err(e),
            };
            match &res {
                // The hold's `then`: what was queued behind it goes out.
                Ok(_) => init_handle.release_hold().await,
                // Its `catch`: `cleanup(e)`, so a query whose launch fields
                // can't be confirmed ends with why (a no-op once cleaned up).
                Err(e) if init_handle.has_prompt_hold() => {
                    init_handle.cleanup_with(e.duplicate(), false).await;
                }
                Err(_) => {}
            }
            let res = res.map_err(|e| match e {
                AgentError::Aborted => InitFailure::Aborted,
                AgentError::AbortedByUser => InitFailure::AbortedByUser,
                e => InitFailure::Failed(Arc::new(e)),
            });
            if let Err(e) = &res {
                tracing::warn!("initialize failed: {e:?}");
            }
            // send_replace: `send` drops the value when no receiver is subscribed yet.
            init_handle.shared.init.send_replace(Some(res));
        };
        tokio::spawn(async move {
            if AssertUnwindSafe(answer).catch_unwind().await.is_err() {
                let failed = InitFailure::Failed(Arc::new(internal_error()));
                after.shared.init.send_replace(Some(Err(failed)));
                after.shared.kill.cancel();
            }
        });

        let query = Query {
            handle,
            messages: rx,
        };
        Ok((query, launching))
    }

    pub fn handle(&self) -> QueryHandle {
        self.handle.clone()
    }

    /// Next SDK message. `None` once the process is gone and the stream is
    /// drained; a non-zero exit surfaces as a final `Err`.
    pub async fn next(&mut self) -> Option<Result<Value, AgentError>> {
        self.messages.recv().await
    }

    pub fn into_parts(
        self,
    ) -> (
        QueryHandle,
        mpsc::UnboundedReceiver<Result<Value, AgentError>>,
    ) {
        (self.handle, self.messages)
    }
}

/// What a query whose reader panicked ends with.
fn internal_error() -> AgentError {
    AgentError::Io(std::io::Error::other(
        "internal error while reading Claude Code's output",
    ))
}

/// The one-shot pattern of every `query({prompt: "<string>"})` caller in
/// `lib/server` (commit messages, customization descriptions, ...): run a
/// single-turn query ([`Query::spawn_prompt`]) and return its first `result`
/// message, then close the query and wait for the CLI to exit, at most 2 s
/// ([`QueryHandle::finish`]), as returning out of the TS `for await` does.
/// `Ok(None)` when the stream ends without a result; the caller decides
/// what a non-`success` subtype means.
pub async fn oneshot(prompt: &str, options: Options) -> Result<Option<Value>, AgentError> {
    let mut q = Query::spawn_prompt(prompt, options).await?;
    let out = loop {
        match q.next().await {
            Some(Ok(msg)) if msg.get("type").is_some_and(|t| t == "result") => break Ok(Some(msg)),
            Some(Ok(_)) => {}
            Some(Err(e)) => break Err(e),
            None => break Ok(None),
        }
    };
    q.handle.finish().await;
    out
}

/// Call before spawning a `Command` that has a `pre_exec` hook, in the
/// parent. A hook keeps `std` off `posix_spawn`, so the child is a `fork`,
/// and on macOS a fork runs libSystem's atfork handlers in the child.
/// libnotify's handler (`_notify_fork_child`) reads its lazily made globals
/// through `os_alloc_once`. If another thread is making them at that moment,
/// the child sees a half-done once-gate whose owner thread it doesn't have,
/// and aborts ("os_once_t is corrupt", "crashed on child side of fork
/// pre-exec"). The parent then sees the CLI die by SIGKILL before it runs.
/// The other thread can be starting an FSEvents stream (the transcript
/// watcher), reading the local time zone, or resolving a host name.
///
/// It can only happen during libnotify's first init in the process, so
/// making the globals once, here, closes the window: a fork after this sees
/// them done. Found by TODO I35: the `session_fake` gate lost about one CLI
/// in every few loaded runs, and a scratch repro (a thread making the
/// globals, six threads forking) lost a child in 752 of 1500 processes, and
/// none with this call first. Rust only: Node's libuv spawns with
/// `posix_spawn` on macOS. Cheap and idempotent.
pub fn prepare_fork() {
    #[cfg(target_os = "macos")]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            unsafe extern "C" {
                // libsystem_notify, part of libSystem.
                fn notify_is_valid_token(val: libc::c_int) -> bool;
            }
            // SAFETY: a read-only lookup in libnotify's token table, which
            // first makes its globals; any int is a valid argument.
            unsafe {
                notify_is_valid_token(0);
            }
        });
    }
}

/// In the child, before exec: close every inherited descriptor above stdio
/// that isn't close-on-exec. On macOS `std` creates pipes and sockets
/// without an atomic `O_CLOEXEC` (no `pipe2`), so a child forked by another
/// thread in that window inherits them. A CLI holding another CLI's stdin
/// keeps it from ever seeing EOF, so a single-turn query whose stdin was
/// closed never finishes. Node is immune (libuv's cloexec lock, and spawns
/// from one thread). Descriptors that are close-on-exec, such as `std`'s own
/// exec-error pipe, are left for exec to close. Use it (`pre_exec`) for
/// any other long-lived child the host spawns, after [`prepare_fork`].
///
/// Until it execs, the child holds a copy of every descriptor the host had,
/// other CLIs' pipes included, so this has to be quick. On macOS it asks
/// the kernel which descriptors are open (`proc_pidinfo`) instead of
/// probing every number up to the descriptor limit: with a limit of 65 536
/// the probe made each spawn's window last 10 ms, and hundreds under load.
/// For that long another CLI whose stdin the host had just ended saw no
/// EOF (the child held a copy of the write end), and each spawn held
/// `SPAWN` that long. The limit is that high or higher ([`fd_limit`]). Linux
/// marks them all close-on-exec with one call.
///
/// [`fd_limit`]: crate::fd_limit
#[cfg(unix)]
pub fn close_leaked_fds() -> std::io::Result<()> {
    // Linux 5.11 and later; an older kernel answers with an error.
    // SAFETY: a system call that takes three numbers.
    #[cfg(target_os = "linux")]
    if unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3 as libc::c_uint,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    } == 0
    {
        return Ok(());
    }
    // The second one takes 64 KB of the spawning thread's stack.
    #[cfg(target_os = "macos")]
    if close_listed::<1024>() || close_listed::<8192>() {
        return Ok(());
    }
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the struct we pass.
    let max = if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } == 0 {
        lim.rlim_cur.min(65_536) as libc::c_int
    } else {
        4096
    };
    for fd in 3..max {
        close_if_inheritable(fd);
    }
    Ok(())
}

/// [`close_leaked_fds`] by the kernel's list of the open descriptors; false,
/// with nothing closed, when there are `MAX` or more.
#[cfg(target_os = "macos")]
fn close_listed<const MAX: usize>() -> bool {
    let mut fds = [libc::proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    }; MAX];
    let size = std::mem::size_of_val(&fds) as libc::c_int;
    // SAFETY: `proc_pidinfo` (a system call) writes at most `size` bytes of
    // `proc_fdinfo` records into the buffer we pass.
    let got = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            size,
        )
    };
    // A full buffer may have been cut short.
    if got <= 0 || got >= size {
        return false;
    }
    let n = got as usize / std::mem::size_of::<libc::proc_fdinfo>();
    for info in &fds[..n] {
        close_if_inheritable(info.proc_fd);
    }
    true
}

/// [`close_leaked_fds`]'s step: close `fd` (above stdio) unless it is
/// close-on-exec.
#[cfg(unix)]
fn close_if_inheritable(fd: libc::c_int) {
    if fd <= 2 {
        return;
    }
    // SAFETY: probing / closing a descriptor number; invalid ones fail with
    // EBADF.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
            libc::close(fd);
        }
    }
}

/// `ProcessTransport.close()`'s timer, once stdin has been ended (by
/// [`QueryHandle::close`], or by the cleanup after the reader threw): an
/// exit within [`CLOSE_GRACE`] ends it; otherwise SIGTERM, and SIGKILL
/// [`KILL_GRACE`] later if the CLI still runs. The SIGTERM also forwards an
/// aborted query's abort, which ends the reader (`forward`). The SDK then
/// signals once more (Node's `signal` option sends its own SIGTERM in the
/// same tick); one SIGTERM here. On Windows the SDK sends no SIGTERM and
/// forwards the abort with the kill. Once the host is exiting
/// ([`begin_exit`]), the grace is cut short and SIGKILL follows
/// [`EXIT_KILL_GRACE`] after the SIGTERM, or after the exit began. `now`
/// (the SDK's `closeNow`, on its next tick) skips the grace too.
async fn close_child(
    child: &mut Child,
    forward: &CancellationToken,
    now: &CancellationToken,
) -> std::io::Result<std::process::ExitStatus> {
    tokio::select! {
        biased;
        s = child.wait() => return s,
        _ = now.cancelled() => {}
        _ = EXITING.cancelled() => {}
        _ = tokio::time::sleep(CLOSE_GRACE) => {}
    }
    let pid = child.id();
    terminate(child);
    if cfg!(unix) {
        forward.cancel();
    }
    let exit_deadline = async {
        EXITING.cancelled().await;
        let grace = EXIT_GRACE.get().copied().unwrap_or(EXIT_KILL_GRACE);
        tokio::time::sleep(grace).await;
    };
    tokio::select! {
        biased;
        s = child.wait() => return s,
        _ = tokio::time::sleep(KILL_GRACE) => {}
        _ = exit_deadline => {}
    }
    if EXITING.is_cancelled() {
        tracing::warn!(
            "Claude Code (pid {pid:?}) still ran after it was asked to stop, and is killed; \
             a SessionEnd hook that takes longer is cut off"
        );
    }
    let _ = child.start_kill();
    forward.cancel();
    child.wait().await
}

#[cfg(unix)]
fn terminate(child: &mut Child) {
    if let Some(pid) = child.id() {
        // SAFETY: plain kill(2) on our own child's pid.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
    }
}

/// The SDK sends no SIGTERM on Windows: only the kill, [`KILL_GRACE`] later.
#[cfg(not(unix))]
fn terminate(_child: &mut Child) {}

fn exit_info(s: &std::process::ExitStatus) -> ExitInfo {
    if let Some(c) = s.code() {
        return ExitInfo::Code(c);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = s.signal() {
            return ExitInfo::Signal(sig);
        }
    }
    ExitInfo::Unknown
}

impl QueryHandle {
    /// This handle's [`QueryId`].
    pub fn id(&self) -> QueryId {
        QueryId(Arc::downgrade(&self.shared))
    }

    pub fn pid(&self) -> Option<u32> {
        self.shared.pid
    }

    pub fn is_closed(&self) -> bool {
        self.shared.closed.is_cancelled() || self.shared.exit.borrow().is_some()
    }

    /// The SDK's `resumeFailed`: the last `result` had `resume_failed: true`
    /// (the CLI couldn't resume the session). The SDK sets `resumeFailed:
    /// true` on whatever error the query then ends with (`setError`); here,
    /// read it once the stream ended with an error.
    pub fn resume_failed(&self) -> bool {
        self.shared.run.lock().unwrap().resume_failed
    }

    /// The SDK's `sessionStopped` (0.3.358): the last `result` had
    /// `session_stopped: true`. Like [`Self::resume_failed`], the SDK sets
    /// `sessionStopped: true` on the error the query then ends with; read it
    /// once the stream ended with an error.
    pub fn session_stopped(&self) -> bool {
        self.shared.run.lock().unwrap().session_stopped
    }

    pub fn stderr_tail(&self) -> String {
        self.shared.stderr_tail.lock().unwrap().clone()
    }

    /// Write one JSON line to the CLI's stdin: `ProcessTransport.write`.
    /// Aborted → [`AgentError::Aborted`]; the CLI exited, a write failed or
    /// the reader ended → [`AgentError::Closed`]; stdin already ended (see
    /// [`end_input`](Self::end_input)) → dropped. A failed write isn't an
    /// error either (Node reports it as a later stdin `error` event): a
    /// request then waits for the cleanup to fail it with the exit's cause.
    pub async fn write_json(&self, v: &Value) -> Result<(), AgentError> {
        self.check_writable()?;
        let mut guard = self.shared.stdin.lock().await;
        self.write_line(&mut guard, v).await
    }

    /// [`Self::write_json`] for a message already turned into its line.
    async fn write_text(&self, line: String) -> Result<(), AgentError> {
        self.check_writable()?;
        let mut guard = self.shared.stdin.lock().await;
        self.write_line_text(&mut guard, line).await
    }

    /// `ProcessTransport.write`'s checks: aborted → [`AgentError::Aborted`];
    /// the CLI exited, a write failed or the reader ended →
    /// [`AgentError::Closed`].
    fn check_writable(&self) -> Result<(), AgentError> {
        if self.shared.aborted.is_cancelled() {
            return Err(AgentError::Aborted);
        }
        if !self.shared.launched.is_cancelled() {
            return Ok(());
        }
        if self.shared.cleaned_up.load(Ordering::Acquire)
            || self.shared.write_failed.load(Ordering::Acquire)
            || self.shared.exit.borrow().is_some()
        {
            return Err(AgentError::Closed);
        }
        Ok(())
    }

    /// The write itself, with stdin already locked (after
    /// [`Self::check_writable`]).
    async fn write_line(
        &self,
        guard: &mut Option<ChildStdin>,
        v: &Value,
    ) -> Result<(), AgentError> {
        // `ProcessTransport.write(JSON.stringify(message) + "\n")`: JS number
        // text (`0.000001`, not serde's `1e-6`) and integer-like keys first,
        // and half an emoji is its escape (GF745).
        self.write_line_text(guard, js::stringify_lone(v)).await
    }

    async fn write_line_text(
        &self,
        guard: &mut Option<ChildStdin>,
        mut line: String,
    ) -> Result<(), AgentError> {
        line.push('\n');
        let Some(stdin) = guard.as_mut() else {
            tracing::debug!("dropping write to ended stdin");
            return Ok(());
        };
        let written = match stdin.write_all(line.as_bytes()).await {
            Ok(()) => stdin.flush().await,
            Err(e) => Err(e),
        };
        if let Err(e) = written {
            tracing::debug!("stdin write failed (child likely exited): {e}");
            self.shared.write_failed.store(true, Ordering::Release);
        }
        Ok(())
    }

    /// Send a prompt (`SDKUserMessage`), e.g.
    /// `{type:"user", message:{role:"user", content}, parent_tool_use_id:null, session_id, uuid}`.
    /// Like each message of the SDK's `streamInput`, it starts a new run
    /// and, under `verbatim_prompts`, gets `client_composed: true`.
    pub async fn send_user_message(&self, msg: &Value) -> Result<(), AgentError> {
        if self.shared.verbatim_prompts
            && let Value::Object(m) = msg
        {
            let mut m = m.clone();
            m.insert("client_composed".into(), json!(true));
            return self.write_held(Value::Object(m), true, None).await;
        }
        self.write_held(msg.clone(), true, None).await
    }

    /// `writeStreamMessage`'s bookkeeping: a prompt starts a new run.
    fn start_run(&self) {
        let mut run = self.shared.run.lock().unwrap();
        run.run_ended = false;
        run.result_received = false;
        run.ceiling_gen += 1;
    }

    /// A write the SDK puts behind its `promptHold` (a prompt, or a host
    /// control request other than [`NOT_HELD`]): queued while the
    /// [`Hold`] is on (and `Ok`), else written now.
    async fn write_held(
        &self,
        value: Value,
        prompt: bool,
        request_id: Option<String>,
    ) -> Result<(), AgentError> {
        if let Hold::Held(queue) = &mut *self.shared.hold.lock().unwrap() {
            queue.push(HeldWrite {
                value,
                prompt,
                request_id,
            });
            return Ok(());
        }
        if prompt {
            self.start_run();
        }
        self.write_json(&value).await
    }

    /// The hold's `then` (`writeBehindPromptHold`): the queued writes go
    /// out in order, ahead of any write made from here on (stdin stays
    /// locked until they're out). Each is skipped once the query is cleaned
    /// up or aborted; a request whose write fails is rejected with the error.
    async fn release_hold(&self) {
        let mut stdin = self.shared.stdin.lock().await;
        let queued = match std::mem::replace(&mut *self.shared.hold.lock().unwrap(), Hold::Off) {
            Hold::Held(queue) => queue,
            Hold::Off => return,
        };
        for w in queued {
            if self.shared.cleaned_up.load(Ordering::Acquire) || self.shared.aborted.is_cancelled()
            {
                continue;
            }
            if w.prompt {
                self.start_run();
            }
            let written = match self.check_writable() {
                Ok(()) => self.write_line(&mut stdin, &w.value).await,
                Err(e) => Err(e),
            };
            if let Err(e) = written
                && let Some(id) = w.request_id
                && let Some(waiter) = self.shared.pending.lock().unwrap().remove(&id)
            {
                let _ = waiter.tx.send(Err(e));
            }
        }
    }

    /// The query has the SDK's `promptHold` (see [`Hold`]).
    fn has_prompt_hold(&self) -> bool {
        self.shared.mcp_via_initialize
    }

    /// `initialize()`'s checks of a successful reply that Rust models: with
    /// external MCP servers in the request, `mcp_servers_applied` must be a
    /// boolean (SDK 0.3.333; 0.3.352's wording), else the session is
    /// refused; `false` only warns.
    fn check_initialize(&self, resp: &Value) -> Result<(), AgentError> {
        if !self.shared.mcp_via_initialize {
            return Ok(());
        }
        match resp.get("mcp_servers_applied") {
            Some(Value::Bool(true)) => Ok(()),
            Some(Value::Bool(false)) => {
                // `process.emitWarning(…, {code: "CLAUDE_SDK_MCP_SERVERS_NOT_APPLIED"})`.
                tracing::warn!(
                    code = "CLAUDE_SDK_MCP_SERVERS_NOT_APPLIED",
                    "Claude Code reported that it did not load the MCP servers sent in the \
                     initialize request, so this session may be running without them. A cloud \
                     session never starts them; otherwise check that no wrapper removes \
                     --await-initialize from the launch."
                );
                Ok(())
            }
            _ => {
                let version = match resp.get("claude_code_version") {
                    Some(Value::String(v)) => format!(" (version {v})"),
                    _ => String::new(),
                };
                Err(AgentError::Refused(format!(
                    "This Claude Code{version} is too old to read MCP servers over stdin, which is \
                     how this SDK sends them by default, so the session was ended and no further \
                     prompt was sent. Update the Claude Code you start through \
                     pathToClaudeCodeExecutable or spawnClaudeCodeProcess to 2.1.326 or newer, \
                     stop setting those options to use the bundled one, or set \
                     mcpServersDelivery: 'argv', which puts the servers' env and headers on \
                     Claude Code's command line, where other users of the machine can read them."
                )))
            }
        }
    }

    /// The SDK's `cleanup(cause, {refused})` started by the host (SDK
    /// 0.3.352): a failed `initialize` behind the hold, or a refusal. Runs
    /// once (a query the reader already cleaned up is left alone): every
    /// waiter fails with `cause`, in-flight callbacks are aborted, the held
    /// writes are dropped, and the stream ends with `cause` (see
    /// [`Self::end_stream`]). The transport is closed: `refused` closes it
    /// now (`closeNow`: stdin ended, SIGTERM on the next tick, SIGKILL 5 s
    /// later), otherwise as `close()` does (2 s for the CLI to exit first).
    async fn cleanup_with(&self, cause: AgentError, refused: bool) {
        let waiters: Vec<_> = {
            let mut pending = self.shared.pending.lock().unwrap();
            if self.shared.cleaned_up.swap(true, Ordering::AcqRel) {
                return;
            }
            pending.drain().map(|(_, w)| w.tx).collect()
        };
        *self.shared.cleanup_cause.lock().unwrap() = Some(cause.duplicate());
        *self.shared.hold.lock().unwrap() = Hold::Off;
        self.shared.closed.cancel();
        for w in waiters {
            let _ = w.send(Err(cause.duplicate()));
        }
        if refused {
            self.shared.kill_now.cancel();
        }
        self.end_input().await;
        self.shared.kill.cancel();
    }

    /// Ends the stream with `err`, or with the cause of a cleanup the host
    /// started (`setError`'s `this.refusal ?? this.cleanupCause ?? e`, and
    /// no `done()` after one).
    fn end_stream(
        &self,
        tx: &mpsc::UnboundedSender<Result<Value, AgentError>>,
        err: Option<AgentError>,
    ) {
        if let Some(e) = self.shared.cleanup_cause.lock().unwrap().take().or(err) {
            let _ = tx.send(Err(e));
        }
    }

    /// Close stdin (no more prompts). The CLI finishes the current turn and exits.
    pub async fn end_input(&self) {
        let mut guard = self.shared.stdin.lock().await;
        if let Some(mut s) = guard.take() {
            let _ = s.shutdown().await;
        }
    }

    /// Abort (the SDK's `abortController.abort()`, what a session's `end()`
    /// does): cancel in-flight callbacks, end stdin, and arm the close timer
    /// ([`CLOSE_GRACE`] for the CLI to exit, then SIGTERM, then SIGKILL
    /// [`KILL_GRACE`] later). Returns once stdin is ended; the stream ends
    /// when the CLI exits, with [`AgentError::AbortedByUser`].
    pub async fn close(&self) {
        self.shared.aborted.cancel();
        self.shared.closed.cancel();
        // A write stuck on a CLI that stopped reading holds stdin, and only
        // the CLI's end frees it. The SDK's `stdin.end()` never blocks: its
        // timer starts either way.
        let exit = async {
            EXITING.cancelled().await;
            tokio::time::sleep(EXIT_STDIN).await;
        };
        tokio::select! {
            biased;
            _ = self.end_input() => {}
            _ = tokio::time::sleep(CLOSE_GRACE) => {}
            _ = exit => {}
        }
        self.shared.kill.cancel();
    }

    /// Break out of the SDK's `for await` (its `return()`), as the one-shot
    /// callers do: [`close`](Self::close), then wait for the CLI to exit,
    /// at most [`CLOSE_GRACE`] (the cleanup races `waitForExit()` with
    /// 2000 ms).
    pub async fn finish(&self) {
        self.close().await;
        let _ = tokio::time::timeout(CLOSE_GRACE, self.wait_exit()).await;
    }

    /// Wait for the process to exit.
    pub async fn wait_exit(&self) -> ExitInfo {
        let mut rx = self.shared.exit.clone();
        loop {
            if let Some(info) = *rx.borrow() {
                return info;
            }
            if rx.changed().await.is_err() {
                return ExitInfo::Unknown;
            }
        }
    }

    /// Whether the CLI has answered `initialize`, so it did start.
    pub fn initialized(&self) -> bool {
        self.shared.initialized.load(Ordering::Acquire)
    }

    /// The `initialize` response (`commands`, `models`, `agents`, `account`, ...).
    pub async fn initialization_result(&self) -> Result<Value, AgentError> {
        // No race with `closed` here: once the query is closed or its
        // stdout ends, the init task settles promptly, and a response that
        // did arrive must still win (the SDK's `initialization` stays
        // resolved after the stream ends).
        let mut rx = self.shared.init.subscribe();
        loop {
            match rx.borrow_and_update().clone() {
                Some(Ok(v)) => return Ok(v),
                Some(Err(InitFailure::Aborted)) => return Err(AgentError::Aborted),
                Some(Err(InitFailure::AbortedByUser)) => return Err(AgentError::AbortedByUser),
                Some(Err(InitFailure::Failed(e))) => return Err(e.duplicate()),
                None => {}
            }
            if rx.changed().await.is_err() {
                return Err(AgentError::QueryClosed);
            }
        }
    }

    /// Send a control request and await its `response` payload: the SDK's
    /// `Query.request`. Once the reader ended it fails up front
    /// ([`AgentError::QueryClosed`]); a request still waiting then gets the
    /// cleanup's cause (the exit's error), or `QueryClosed` without one.
    pub async fn request(&self, body: Value) -> Result<Value, AgentError> {
        let (id, rx) = self.write_control_request(body, None).await?;
        self.await_reply(&id, rx).await
    }

    /// `request(body, opts, interruptedBy)`: `interrupted_by` goes in the
    /// envelope after `request` (SDK 0.3.352). Held behind the [`Hold`]
    /// unless the subtype is one of [`NOT_HELD`].
    async fn write_control_request(
        &self,
        body: Value,
        interrupted_by: Option<Value>,
    ) -> Result<(String, oneshot::Receiver<ControlReply>), AgentError> {
        let n = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let id = format!(
            "req_{n}_{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let (tx, rx) = oneshot::channel();
        let initialize = body.get("subtype").and_then(Value::as_str) == Some("initialize");
        {
            let mut pending = self.shared.pending.lock().unwrap();
            if self.shared.cleaned_up.load(Ordering::Acquire) {
                return Err(AgentError::QueryClosed);
            }
            pending.insert(id.clone(), Waiter { tx, initialize });
        }
        let held = !body
            .get("subtype")
            .and_then(Value::as_str)
            .is_some_and(|s| NOT_HELD.contains(&s));
        let mut msg = json!({"request_id": id, "type": "control_request", "request": body});
        if let Some(by) = interrupted_by {
            msg["interrupted_by"] = by;
        }
        let written = if held {
            self.write_held(msg, false, Some(id.clone())).await
        } else {
            self.write_json(&msg).await
        };
        if let Err(e) = written {
            self.shared.pending.lock().unwrap().remove(&id);
            return Err(e);
        }
        Ok((id, rx))
    }

    async fn await_reply(
        &self,
        id: &str,
        rx: oneshot::Receiver<ControlReply>,
    ) -> Result<Value, AgentError> {
        // The cleanup fails every waiter, an abort's included: since SDK
        // 0.3.352 an aborted query's cleanup runs at the CLI's exit, with
        // the exit handler's abort error ([`AgentError::AbortedByUser`]),
        // so a request in flight at the abort waits for the exit too (0.3.327
        // failed it right away with the forwarded abort's "Operation
        // aborted"). A reply that arrives before the exit still wins.
        let r = rx.await.unwrap_or(Err(AgentError::QueryClosed));
        self.shared.pending.lock().unwrap().remove(id);
        r
    }

    // ---- typed control requests (names follow the TS Query methods) ----

    /// A plain `interrupt()`: the ids of queued prompts that are still
    /// pending (none when the CLI sent no receipt).
    pub async fn interrupt(&self) -> Result<Vec<String>, AgentError> {
        Ok(self
            .interrupt_with(&InterruptOptions::default())
            .await?
            .map(|r| r.still_queued)
            .unwrap_or_default())
    }

    /// `interrupt(opts)` (SDK 0.3.352): `{subtype: "interrupt",
    /// cancel_queued?, cancel_loop_wakeups?}`, with `interrupted_by` on the
    /// envelope. The receipt is `None` unless the reply's `still_queued` is
    /// an array; non-strings are dropped from its lists.
    pub async fn interrupt_with(
        &self,
        opts: &InterruptOptions,
    ) -> Result<Option<InterruptReceipt>, AgentError> {
        let sent = self.send_interrupt(opts).await?;
        self.interrupt_receipt(sent).await
    }

    /// The write of [`Self::interrupt_with`] alone: what is sent after it
    /// comes after the interrupt. The answer is [`Self::interrupt_receipt`]'s.
    pub async fn send_interrupt(
        &self,
        opts: &InterruptOptions,
    ) -> Result<SentInterrupt, AgentError> {
        let mut body = Map::new();
        body.insert("subtype".into(), json!("interrupt"));
        if opts.cancel_queued {
            body.insert("cancel_queued".into(), json!(true));
        }
        if opts.cancel_loop_wakeups {
            body.insert("cancel_loop_wakeups".into(), json!(true));
        }
        let (id, rx) = self
            .write_control_request(Value::Object(body), opts.interrupted_by.clone())
            .await?;
        Ok(SentInterrupt { id, rx })
    }

    /// The CLI's answer to a [`Self::send_interrupt`].
    pub async fn interrupt_receipt(
        &self,
        sent: SentInterrupt,
    ) -> Result<Option<InterruptReceipt>, AgentError> {
        let r = self.await_reply(&sent.id, sent.rx).await?;
        let strings = |a: &Vec<Value>| -> Vec<String> {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        let Some(Value::Array(still)) = r.get("still_queued") else {
            return Ok(None);
        };
        Ok(Some(InterruptReceipt {
            still_queued: strings(still),
            cancelled: r.get("cancelled").and_then(Value::as_array).map(strings),
            cancelled_loop_wakeups: r
                .get("cancelled_loop_wakeups")
                .filter(|n| n.is_number())
                .cloned(),
        }))
    }

    /// `setPermissionMode(mode)` (SDK 0.3.332+): the mode now in effect,
    /// which is not always the one asked for. `None` when the answer names
    /// no mode, or one outside `PermissionMode` (`"manual"` reads as
    /// `"default"`); the argument is then only a best guess. A refused mode
    /// is an `Err` (the CLI's error reply).
    pub async fn set_permission_mode(&self, mode: &str) -> Result<Option<String>, AgentError> {
        let r = self
            .request(json!({"subtype": "set_permission_mode", "mode": mode}))
            .await?;
        let named = match r.get("mode").and_then(Value::as_str) {
            Some("manual") => Some("default"),
            other => other,
        };
        Ok(named
            .filter(|m| PERMISSION_MODES.contains(m))
            .map(str::to_owned))
    }

    pub async fn set_model(&self, model: Option<&str>) -> Result<(), AgentError> {
        let mut req = json!({"subtype": "set_model"});
        if let Some(m) = model {
            req["model"] = json!(m);
        }
        self.request(req).await.map(|_| ())
    }

    pub async fn set_max_thinking_tokens(
        &self,
        tokens: Option<u64>,
        display: Option<&str>,
    ) -> Result<(), AgentError> {
        let mut req = json!({"subtype": "set_max_thinking_tokens", "max_thinking_tokens": tokens});
        if let Some(d) = display {
            req["thinking_display"] = json!(d);
        }
        self.request(req).await.map(|_| ())
    }

    pub async fn apply_flag_settings(&self, settings: Value) -> Result<(), AgentError> {
        self.request(json!({"subtype": "apply_flag_settings", "settings": settings}))
            .await
            .map(|_| ())
    }

    /// `mcpServerStatus()`: the reply's `mcpServers`, `Null` when it has
    /// none (the SDK returns `undefined`).
    pub async fn mcp_server_status(&self) -> Result<Value, AgentError> {
        let r = self.request(json!({"subtype": "mcp_status"})).await?;
        Ok(r.get("mcpServers").cloned().unwrap_or(Value::Null))
    }

    pub async fn reconnect_mcp_server(&self, name: &str) -> Result<(), AgentError> {
        self.request(json!({"subtype": "mcp_reconnect", "serverName": name}))
            .await
            .map(|_| ())
    }

    /// `mcpAuthenticate(name)`: starts a sign-in to a server that wants one.
    /// The reply has the page to open (`authUrl`) and whether the user has to
    /// (`requiresUserAction`). The SDK's other two arguments are left out of
    /// the message when they aren't given, as here.
    pub async fn mcp_authenticate(&self, name: &str) -> Result<Value, AgentError> {
        self.request(json!({"subtype": "mcp_authenticate", "serverName": name}))
            .await
    }

    /// `mcpSubmitOAuthCallbackUrl(name, url)`: the address the browser was
    /// sent to at the end of that sign-in.
    pub async fn mcp_submit_oauth_callback_url(
        &self,
        name: &str,
        url: &str,
    ) -> Result<(), AgentError> {
        self.request(json!({
            "subtype": "mcp_oauth_callback_url",
            "serverName": name,
            "callbackUrl": url,
        }))
        .await
        .map(|_| ())
    }

    pub async fn toggle_mcp_server(&self, name: &str, enabled: bool) -> Result<(), AgentError> {
        self.request(json!({"subtype": "mcp_toggle", "serverName": name, "enabled": enabled}))
            .await
            .map(|_| ())
    }

    pub async fn stop_task(&self, task_id: &str) -> Result<(), AgentError> {
        self.request(json!({"subtype": "stop_task", "task_id": task_id}))
            .await
            .map(|_| ())
    }

    /// `rewindFiles(userMessageId, opts?)`: the CLI's `RewindFilesResult`.
    /// `dry_run: None` leaves the key out, as `JSON.stringify` drops the
    /// SDK's `opts?.dryRun` when it is `undefined`.
    pub async fn rewind_files(
        &self,
        user_message_id: &str,
        dry_run: Option<bool>,
    ) -> Result<Value, AgentError> {
        let mut body = json!({"subtype": "rewind_files", "user_message_id": user_message_id});
        if let Some(d) = dry_run {
            body["dry_run"] = json!(d);
        }
        self.request(body).await
    }

    /// `getContextUsage(opts?)` — `opts` (e.g. `{detail:"summary"}`) is spread
    /// into the request body.
    pub async fn get_context_usage(&self, opts: Option<Value>) -> Result<Value, AgentError> {
        let mut body = json!({"subtype": "get_context_usage"});
        if let Some(Value::Object(o)) = opts {
            for (k, v) in o {
                body[k] = v;
            }
        }
        self.request(body).await
    }

    /// `seedReadState(path, mtime)`: tell the CLI a file was already read at
    /// `mtime` (ms), so an Edit after a resume doesn't demand a fresh Read.
    pub async fn seed_read_state(&self, path: &str, mtime: i64) -> Result<(), AgentError> {
        self.request(json!({"subtype": "seed_read_state", "path": path, "mtime": mtime}))
            .await
            .map(|_| ())
    }

    /// `updateSettings(source, settings)`: write `settings` into one settings
    /// layer (`"userSettings"`, `"projectSettings"`, `"localSettings"`, …).
    pub async fn update_settings(&self, source: &str, settings: Value) -> Result<(), AgentError> {
        self.request(json!({"subtype": "update_settings", "source": source, "settings": settings}))
            .await
            .map(|_| ())
    }

    /// `getSettings()`: `{effective, applied, …}` as the CLI reports it.
    pub async fn get_settings(&self) -> Result<Value, AgentError> {
        self.request(json!({"subtype": "get_settings"})).await
    }

    /// `renameSession(title, sessionId)`: the CLI's `rename_session` control
    /// request with `source: "host"`, which it counts as a user rename. An
    /// absent `sessionId` is left out, as `JSON.stringify` drops it.
    pub async fn rename_session(
        &self,
        title: &str,
        session_id: Option<&str>,
    ) -> Result<Value, AgentError> {
        let mut body = Map::new();
        body.insert("subtype".into(), json!("rename_session"));
        body.insert("title".into(), json!(title));
        body.insert("source".into(), json!("host"));
        if let Some(id) = session_id {
            body.insert("session_id".into(), json!(id));
        }
        self.request(Value::Object(body)).await
    }

    /// `submitFeedback(description, opts)`. Unset options are omitted, like
    /// `JSON.stringify` dropping the SDK's `undefined` fields.
    pub async fn submit_feedback(
        &self,
        description: &str,
        opts: &FeedbackOptions,
    ) -> Result<Value, AgentError> {
        let mut body = Map::new();
        body.insert("subtype".into(), json!("submit_feedback"));
        body.insert("description".into(), json!(description));
        for (k, v) in [
            ("surface", opts.surface.as_deref().map(Value::from)),
            ("draft_id", opts.draft_id.as_deref().map(Value::from)),
            ("type", opts.kind.as_deref().map(Value::from)),
            ("title", opts.title.as_deref().map(Value::from)),
            ("area", opts.area.as_deref().map(Value::from)),
            ("attach_transcript", opts.attach_transcript.map(Value::from)),
            ("save_locally", opts.save_locally.map(Value::from)),
        ] {
            if let Some(v) = v {
                body.insert(k.into(), v);
            }
        }
        self.request(Value::Object(body)).await
    }

    /// `setMcpServers(servers)`: replace the session's dynamic MCP servers.
    ///
    /// Same reconcile as the TS SDK:
    /// - in-process servers missing from `servers` are disconnected, even the
    ///   ones passed to `Options` at spawn;
    /// - new ones are connected;
    /// - a name that's already connected keeps its existing instance;
    /// - the request lists the external configs first, then
    ///   `{type: "sdk", name, ...settings}` for each in-process server;
    /// - a `null` external config fails with the SDK's `TypeError` text
    ///   before anything changes, and a server named `__proto__` is dropped.
    ///
    /// Returns `{added, removed, errors}` from the CLI.
    pub async fn set_mcp_servers(
        &self,
        mut servers: IndexMap<String, McpServerConfig>,
    ) -> Result<Value, AgentError> {
        // The SDK reads `config.type` off every entry before it changes
        // anything, so a `null` one throws there.
        if servers
            .values()
            .any(|c| matches!(c, McpServerConfig::External(Value::Null)))
        {
            return Err(AgentError::InvalidOptions(
                "Cannot read properties of null (reading 'type')".into(),
            ));
        }
        // Then it sorts them into plain objects (`bucket[name] = config`),
        // where `__proto__` sets the prototype instead of adding a key: that
        // server never reaches the request.
        servers.shift_remove("__proto__");
        let mut external = Map::new();
        let mut sdk_entries = Vec::new();
        {
            let mut live = self.shared.callbacks.sdk_mcp.lock().unwrap();
            let wanted: IndexMap<&String, &Arc<dyn SdkMcpServer>> = servers
                .iter()
                .filter_map(|(k, v)| match v {
                    McpServerConfig::Sdk(s) => Some((k, s)),
                    McpServerConfig::External(_) => None,
                })
                .collect();
            live.retain(|name, _| wanted.contains_key(name));
            for (name, server) in &wanted {
                if !live.contains_key(*name) {
                    live.insert((*name).clone(), Arc::clone(server));
                }
            }
            for (name, cfg) in &servers {
                match cfg {
                    McpServerConfig::External(v) => {
                        external.insert(name.clone(), v.clone());
                    }
                    McpServerConfig::Sdk(_) => {
                        // `{type: "sdk", name, ...settings}` of the CONNECTED
                        // instance (a kept one keeps its old settings).
                        let mut entry = Map::new();
                        entry.insert("type".into(), json!("sdk"));
                        entry.insert("name".into(), json!(name));
                        if let Some(server) = live.get(name) {
                            entry.extend(server.settings().to_json());
                        }
                        sdk_entries.push((name.clone(), Value::Object(entry)));
                    }
                }
            }
        }
        external.extend(sdk_entries);
        self.request(json!({"subtype": "mcp_set_servers", "servers": external}))
            .await
    }

    /// Names of the in-process MCP servers currently connected.
    pub fn sdk_mcp_server_names(&self) -> Vec<String> {
        self.shared
            .callbacks
            .sdk_mcp
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    }

    /// `reloadPlugins({holdOnCacheImpact})`: `hold_on_cache_impact: true` is
    /// sent only when set (the SDK spreads `…holdOnCacheImpact && {…}`).
    pub async fn reload_plugins(&self, hold_on_cache_impact: bool) -> Result<Value, AgentError> {
        let mut body = json!({"subtype": "reload_plugins"});
        if hold_on_cache_impact {
            body["hold_on_cache_impact"] = json!(true);
        }
        let reply = self.request(body).await?;
        if !is_held(&reply)
            && let Some(agents @ Value::Array(_)) = reply.get("agents")
        {
            self.shared.run.lock().unwrap().latest_agents = Some(agents.clone());
        }
        Ok(reply)
    }

    /// See `latest_agents`; `None` before a reload.
    pub fn reloaded_agents(&self) -> Option<Value> {
        self.shared.run.lock().unwrap().latest_agents.clone()
    }

    /// `reloadOutputStyles()`: the styles there are now.
    pub async fn reload_output_styles(&self) -> Result<Value, AgentError> {
        self.request(json!({"subtype": "reload_output_styles"}))
            .await
    }

    /// `backgroundTasks(toolUseId?)`: `response.backgrounded ?? true`. Without
    /// a tool use id, every running foreground task is backgrounded.
    pub async fn background_tasks(&self, tool_use_id: Option<&str>) -> Result<bool, AgentError> {
        let mut body = json!({"subtype": "background_tasks"});
        if let Some(id) = tool_use_id {
            body["tool_use_id"] = json!(id);
        }
        let r = self.request(body).await?;
        Ok(r.get("backgrounded")
            .filter(|v| !v.is_null())
            .is_none_or(|v| v.as_bool().unwrap_or(true)))
    }

    /// `usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET({skipBehaviors})`
    /// (`get_usage`): plan rate limits plus, unless skipped, the local
    /// transcript `behaviors` scan.
    pub async fn get_usage(&self, skip_behaviors: bool) -> Result<Value, AgentError> {
        let mut body = json!({"subtype": "get_usage"});
        if skip_behaviors {
            body["skip_behaviors"] = json!(true);
        }
        self.request(body).await
    }

    /// The last `system/commands_changed` list, else the `initialize` one.
    pub async fn supported_commands(&self) -> Result<Value, AgentError> {
        let init = self.initialization_result().await?;
        let latest = self.shared.run.lock().unwrap().latest_commands.clone();
        Ok(latest
            .or_else(|| init.get("commands").cloned())
            .unwrap_or(json!([])))
    }

    pub async fn supported_models(&self) -> Result<Value, AgentError> {
        Ok(self
            .initialization_result()
            .await?
            .get("models")
            .cloned()
            .unwrap_or(json!([])))
    }

    pub async fn supported_agents(&self) -> Result<Value, AgentError> {
        Ok(self
            .initialization_result()
            .await?
            .get("agents")
            .cloned()
            .unwrap_or(json!([])))
    }

    pub async fn account_info(&self) -> Result<Value, AgentError> {
        Ok(self
            .initialization_result()
            .await?
            .get("account")
            .cloned()
            .unwrap_or(Value::Null))
    }

    // ---- inbound ----

    /// One stdout line, as the SDK's `readMessages` loop body handles it.
    /// `false` when the SDK's reader would throw on it (see
    /// [`Self::redeliver_prompts`]): the query is then cleaned up and no
    /// later line is read.
    fn dispatch_line(
        &self,
        line: &str,
        tx: &mpsc::UnboundedSender<Result<Value, AgentError>>,
    ) -> bool {
        // Blank by JS `trim`, but parsed untrimmed: `JSON.parse` only skips
        // JSON whitespace, so e.g. an NBSP-padded line is dropped.
        if js::trim(line).is_empty() {
            return true;
        }
        // `JSON.parse`: a lone-surrogate escape reads as U+FFFD (the SDK
        // keeps the lone surrogate), a number past f64 as `null`, and
        // nesting past [`js::MAX_READ_DEPTH`] is cut.
        let js::Read { value: v, cut } = match js::read(line) {
            Ok(read) => read,
            Err(e) => {
                tracing::debug!(
                    "ignoring non-JSON stdout line ({e}): {}",
                    truncate(line, 200)
                );
                return true;
            }
        };
        if cut {
            tracing::warn!("a stdout line nests too deeply; its inner levels are left out");
        }
        if v.is_null() {
            // The reader's first `e.type` throws on a `null` line, before
            // any bookkeeping.
            self.reader_threw(read_prop_error("null", "type"));
            return false;
        }
        match v.get("type").and_then(Value::as_str) {
            Some("control_response") => {
                let resp = v.get("response").cloned().unwrap_or(Value::Null);
                let Some(id) = resp.get("request_id").and_then(Value::as_str) else {
                    return true;
                };
                let Some(waiter) = self.shared.pending.lock().unwrap().remove(id) else {
                    return true;
                };
                let reply = if resp.get("subtype").and_then(Value::as_str) == Some("success") {
                    Ok(resp.get("response").cloned().unwrap_or_else(|| json!({})))
                } else {
                    // `Object.assign(Error(error), {errorCode}, refusalCause && {refusalCause})`.
                    Err(AgentError::ControlError {
                        message: resp
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("control request failed")
                            .to_owned(),
                        error_code: crate::error::reply_code(resp.get("error_code")),
                        refusal_cause: crate::error::reply_code(resp.get("refusal_cause")),
                    })
                };
                // `request()`'s handler settles the waiter, then (error
                // replies too) redelivers the prompts an `initialize` reply
                // lists. The waiter's continuation runs after those
                // callbacks started, so it is told last.
                let keep_reading = if waiter.initialize {
                    if reply.is_ok() {
                        self.shared.initialized.store(true, Ordering::Release);
                    }
                    let faithful = faithful(line, &v);
                    let faithful = faithful.as_ref().and_then(|f| f.get("response"));
                    self.redeliver_prompts(&resp, faithful, cut)
                } else {
                    if [
                        "pending_permission_requests",
                        "pending_user_dialog_requests",
                    ]
                    .iter()
                    .any(|k| resp.get(*k).is_some_and(js::truthy))
                    {
                        tracing::debug!(
                            "ignoring prompt-redelivery fields on a non-initialize response"
                        );
                    }
                    true
                };
                let _ = waiter.tx.send(reply);
                keep_reading
            }
            Some("control_request") => {
                let faithful = faithful(line, &v);
                self.start_control_request(ControlRequest {
                    value: v,
                    faithful,
                    cut,
                });
                true
            }
            Some("control_cancel_request") => {
                // `handleControlCancelRequest`: abort and forget it, so the
                // same id can be delivered again.
                let cancelled = v
                    .get("request_id")
                    .and_then(Value::as_str)
                    .and_then(|id| self.shared.inflight.lock().unwrap().remove(id));
                if let Some((_, tok)) = cancelled {
                    tok.cancel();
                }
                true
            }
            Some("keep_alive") | Some("transcript_mirror") => true,
            _ => match self.read_message(&v) {
                Ok(keep) => {
                    // After a cleanup with a cause the stream has ended.
                    if keep && self.shared.cleanup_cause.lock().unwrap().is_none() {
                        let _ = tx.send(Ok(v));
                    }
                    true
                }
                Err(message) => {
                    self.reader_threw(message);
                    false
                }
            },
        }
    }

    /// `handleControlRequest`, which the SDK calls without awaiting it, so
    /// each callback runs up to its first `await` in arrival order (two
    /// `can_use_tool`s prompt in the CLI's order). Poll once here for the
    /// same; a task finishes the rest.
    fn start_control_request(&self, v: ControlRequest) {
        let this = self.clone();
        let mut fut = Box::pin(async move { this.handle_control_request(v).await });
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        if fut.as_mut().poll(&mut cx).is_pending() {
            tokio::spawn(fut);
        }
    }

    /// The SDK's `processPendingPermissionRequests` and
    /// `processPendingUserDialogRequests` on an `initialize` reply: each
    /// listed request goes through `handleControlRequest` like a live one
    /// (so an id already in flight is skipped), `can_use_tool`s with
    /// `server_policy_ask_only` cleared. `false` when walking the lists
    /// throws (see [`pending_prompts`]): the SDK's reader then fails, so the
    /// query is cleaned up with V8's `TypeError`. The requests listed before
    /// the throw are still handled first. The SDK's reader closes its line
    /// iterator before its `catch` runs, so a callback that settles within
    /// those few microtasks is still answered and a slower one is aborted;
    /// here, one that settles on its first poll is answered.
    ///
    /// `faithful` is `resp` as [`ControlRequest::faithful`] has it, and `cut`
    /// says the reply's line was cut: the prompts that nest that deep are
    /// then refused.
    fn redeliver_prompts(&self, resp: &Value, faithful: Option<&Value>, cut: bool) -> bool {
        let (requests, threw) = pending_prompts(resp);
        let mut faithful = faithful.map_or_else(Vec::new, |f| pending_prompts(f).0);
        // The same walk over the same shape lists the same prompts.
        if faithful.len() != requests.len() {
            faithful.clear();
        }
        let mut faithful = faithful.into_iter();
        // The SDK dispatches the whole batch synchronously, and a handler
        // unregisters its id only after an `await`, so an id listed twice
        // (in either list) is a duplicate even when its first callback
        // settles at once, as it may here on the first poll.
        let mut batch = std::collections::HashSet::new();
        for v in requests {
            let faithful = faithful.next();
            if let Some(id) = v.get("request_id").and_then(Value::as_str)
                && !batch.insert(id.to_owned())
            {
                tracing::debug!("duplicate delivery of in-flight request {id}");
                continue;
            }
            // A prompt sits 3 containers deep in the line: the message, its
            // `response` and the list.
            let cut = cut && js::nests(&v, js::MAX_READ_DEPTH - 3);
            self.start_control_request(ControlRequest {
                value: v,
                faithful,
                cut,
            });
        }
        match threw {
            None => true,
            Some(message) => {
                self.reader_threw(message);
                false
            }
        }
    }

    /// `readMessages`' `catch` for an error thrown while reading (a
    /// `TypeError` from [`pending_prompts`]), and `cleanup(e)`'s synchronous
    /// part: the error (swapped for the last error result's text, like an
    /// exit error) fails every waiter, and in-flight callbacks are aborted
    /// (their tokens are children of `closed`). The reader task then closes
    /// the transport, and ends the stream with the error once the cleanup
    /// is done.
    fn reader_threw(&self, message: String) {
        let err = match self.error_result() {
            Some(result) => {
                tracing::debug!("replacing exit error with result text. Original: {message}");
                AgentError::ErrorResult(Box::new(result))
            }
            None => AgentError::TypeError(message),
        };
        let waiters: Vec<_> = {
            let mut pending = self.shared.pending.lock().unwrap();
            self.shared.cleaned_up.store(true, Ordering::Release);
            pending.drain().map(|(_, w)| w.tx).collect()
        };
        for w in waiters {
            let _ = w.send(Err(err.duplicate()));
        }
        *self.shared.thrown.lock().unwrap() = Some(err);
        self.shared.closed.cancel();
    }

    /// `readMessages`' bookkeeping for one SDK message. `Ok(false)` when the
    /// SDK drops the message instead of yielding it, `Err` with V8's
    /// `TypeError` message when its reader throws on it (a line that is a
    /// string, number or boolean, SDK 0.3.352).
    fn read_message(&self, v: &Value) -> Result<bool, String> {
        let mut run = self.shared.run.lock().unwrap();
        let ty = v.get("type").and_then(Value::as_str);
        let subtype = v.get("subtype").and_then(Value::as_str);
        if (ty, subtype) == (Some("system"), Some("commands_changed"))
            && let Some(commands @ Value::Array(_)) = v.get("commands")
        {
            run.latest_commands = Some(commands.clone());
        }
        match (ty, subtype) {
            // Yielded without touching any state; since SDK 0.3.327 a
            // `session_writes_lost` / `plugin_install` notice doesn't clear
            // the last error result either, and since 0.3.352 neither does a
            // `ui_*` system message with an `op` (`String(subtype)`).
            (
                Some("system"),
                Some(
                    "post_turn_summary"
                    | "task_summary"
                    | "session_metadata"
                    | "session_writes_lost"
                    | "plugin_install",
                ),
            )
            | (Some("active_goal" | "autocompact_state"), _) => {}
            (Some("system"), _)
                if js::to_string(v.get("subtype")).starts_with("ui_") && v.get("op").is_some() => {}
            (Some("result"), _) => {
                let success = subtype == Some("success");
                run.last_error_result =
                    result_error_text(v)
                        .filter(js::truthy)
                        .map(|text| LastErrorResult {
                            text,
                            api_error: v.get("api_error").filter(|_| success).cloned(),
                            api_error_code: v.get("api_error_code").filter(|_| success).cloned(),
                        });
                run.startup_failure_reason = v
                    .get("startup_failure_reason")
                    .filter(|_| v.get("is_error").is_some_and(js::truthy))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                run.startup_failure_label_length = v.get("startup_failure_label_length").cloned();
                run.resume_failed = v.get("resume_failed") == Some(&Value::Bool(true));
                run.session_stopped = v.get("session_stopped") == Some(&Value::Bool(true));
                run.model_less_turn_ended = success
                    && !v.get("is_error").is_some_and(js::truthy)
                    && v.get("num_turns").and_then(Value::as_f64) == Some(0.0)
                    && v.get("result").and_then(Value::as_str) == Some("");
                if !run.model_less_turn_ended {
                    run.error_before_model_less_turns = run.last_error_result.clone();
                }
                run.result_received = true;
                let idle_or_unknown = run.session_state.as_ref().is_none_or(|s| s == "idle");
                if idle_or_unknown || !self.has_bidirectional_needs() {
                    self.end_run(&mut run);
                } else {
                    self.arm_run_end_ceiling(&mut run);
                }
            }
            (Some("system"), Some("session_state_changed")) => {
                let state = v.get("state");
                run.session_state = state.cloned();
                if state.is_some_and(|s| s == "idle") {
                    if run.result_received {
                        self.end_run(&mut run);
                    }
                } else if !(run.single_user_turn && run.run_ended) {
                    run.run_ended = false;
                    if state.is_some_and(|s| s == "requires_action") {
                        run.ceiling_gen += 1;
                    } else if run.result_received {
                        self.arm_run_end_ceiling(&mut run);
                    }
                }
                // Meant for the host's own bookkeeping, not the consumer.
                if v.get("sdk_host_only") == Some(&Value::Bool(true)) {
                    return Ok(false);
                }
            }
            _ => {
                run.last_error_result = None;
                run.startup_failure_reason = None;
                run.startup_failure_label_length = None;
                // What ends a run of model-less turns: a compaction among
                // system messages; since SDK 0.3.352 not a rate limit event
                // or a sub-agent's message (`"parent_tool_use_id" in e`,
                // which throws on a line that isn't an object).
                let ends_model_less = match ty {
                    Some("system") => subtype == Some("compact_boundary"),
                    Some("rate_limit_event") => false,
                    _ => match v {
                        Value::Object(m) => m.get("parent_tool_use_id").is_none_or(Value::is_null),
                        Value::Array(_) => true,
                        _ => {
                            return Err(format!(
                                "Cannot use 'in' operator to search for 'parent_tool_use_id' in {}",
                                js::to_string(Some(v))
                            ));
                        }
                    },
                };
                if (ty, subtype) == (Some("system"), Some("init")) {
                    run.model_less_turn_ended = false;
                } else if ends_model_less {
                    run.error_before_model_less_turns = None;
                    run.model_less_turn_ended = false;
                }
                // Top-level output means the run is still going.
                if matches!(ty, Some("assistant" | "stream_event"))
                    && v.get("parent_tool_use_id") == Some(&Value::Null)
                    && !(run.single_user_turn && run.run_ended)
                {
                    run.run_ended = false;
                    run.ceiling_gen += 1;
                }
            }
        }
        Ok(true)
    }

    /// What the reader swaps an exit error for: the last error result, or,
    /// after model-less turns, the error from before them, with the latest
    /// result's startup fields.
    fn error_result(&self) -> Option<ErrorResult> {
        let run = self.shared.run.lock().unwrap();
        let last = match &run.last_error_result {
            Some(last) => last,
            None if run.model_less_turn_ended => run.error_before_model_less_turns.as_ref()?,
            None => return None,
        };
        Some(ErrorResult {
            text: js::to_string(Some(&last.text)),
            api_error: last.api_error.clone(),
            api_error_code: last.api_error_code.clone(),
            startup_failure_reason: run.startup_failure_reason.clone(),
            startup_failure_label_length: run.startup_failure_label_length.clone(),
        })
    }

    /// `hasBidirectionalNeeds()`: something may still ask the host for a
    /// control answer after the result.
    fn has_bidirectional_needs(&self) -> bool {
        let cb = &self.shared.callbacks;
        cb.can_use_tool.is_some()
            || cb.on_elicitation.is_some()
            || self.shared.hooks_configured
            || !cb.sdk_mcp.lock().unwrap().is_empty()
    }

    /// `endRun()`: for a single-turn query, close stdin.
    fn end_run(&self, run: &mut RunState) {
        if run.run_ended {
            return;
        }
        run.run_ended = true;
        run.ceiling_gen += 1;
        if run.single_user_turn {
            let this = self.clone();
            tokio::spawn(async move { this.end_input().await });
        }
    }

    /// `armRunEndCeiling()`: end the run if no `idle` comes in time.
    fn arm_run_end_ceiling(&self, run: &mut RunState) {
        run.ceiling_gen += 1;
        let ms = self.shared.run_end_ceiling_ms;
        if run.run_ended || self.shared.closed.is_cancelled() || ms <= 0.0 {
            return;
        }
        let armed = run.ceiling_gen;
        let this = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms.min(TIMEOUT_MAX_MS) as u64)).await;
            let mut run = this.shared.run.lock().unwrap();
            if run.ceiling_gen == armed {
                tracing::debug!("no 'idle' {ms}ms after the last result, ending the run");
                this.end_run(&mut run);
            }
        });
    }

    async fn handle_control_request(&self, request: ControlRequest) {
        let ControlRequest {
            value: v,
            faithful,
            cut,
        } = request;
        let Some(request_id) = v
            .get("request_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return;
        };
        if self.shared.closed.is_cancelled() {
            return;
        }
        let token = self.shared.closed.child_token();
        let generation = self.shared.next_inflight.fetch_add(1, Ordering::Relaxed);
        {
            let mut inflight = self.shared.inflight.lock().unwrap();
            if inflight.contains_key(&request_id) {
                tracing::debug!("duplicate delivery of in-flight request {request_id}");
                return;
            }
            inflight.insert(request_id.clone(), (generation, token.clone()));
        }
        let result = if cut {
            // The callback would see, and an allowed tool would run, an
            // input with a part missing.
            Err(ReplyError {
                message: "The request nests too deeply to be handled".into(),
                code: None,
            })
        } else {
            self.process_control_request(&request_id, v.get("request"), token)
                .await
        };
        let faithful = faithful.as_ref();
        let result = match (result, faithful) {
            (Ok(Some(reply)), Some(f)) => Ok(Some(restore_reply(&reply, &v, f))),
            (result, _) => result,
        };
        self.reply_to_control_request(&request_id, result, faithful.is_some())
            .await;
        // `finally`: unless a cancel dropped it (and the id was delivered
        // again since).
        let mut inflight = self.shared.inflight.lock().unwrap();
        if inflight
            .get(&request_id)
            .is_some_and(|(g, _)| *g == generation)
        {
            inflight.remove(&request_id);
        }
    }

    /// Writes `handleControlRequest`'s reply, unless the query was cleaned
    /// up meanwhile (`cleanupPerformed`) or the request is left unanswered.
    /// `lone`: the reply may hold [`js::lone`] stand-ins, to be written as
    /// the escapes `JSON.stringify` writes.
    async fn reply_to_control_request(
        &self,
        request_id: &str,
        result: Result<Option<Value>, ReplyError>,
        lone: bool,
    ) {
        if self.shared.closed.is_cancelled() || self.shared.cleaned_up.load(Ordering::Acquire) {
            return;
        }
        let msg = match result {
            Ok(None) => return, // leave unanswered
            Ok(Some(resp)) => json!({
                "type": "control_response",
                "response": {"subtype": "success", "request_id": request_id, "response": resp},
            }),
            // `...(e instanceof ErrorWithCode && { error_code: e.errorCode })`
            Err(ReplyError { message, code }) => {
                let mut response =
                    json!({"subtype": "error", "request_id": request_id, "error": message});
                if let Some(code) = code {
                    response["error_code"] = json!(code);
                }
                json!({"type": "control_response", "response": response})
            }
        };
        let line = if lone {
            js::stringify_lone(&msg)
        } else {
            js::stringify(&msg)
        };
        if let Err(e) = self.write_text(line).await {
            tracing::error!("control response write failed: {e}");
        }
    }

    /// `processControlRequest`. `Ok(None)` leaves the request unanswered
    /// (the SDK's `fc` sentinel); `Err` is the error reply's message, as
    /// `rt(e)` prints the thrown value, and its `error_code` when the SDK
    /// throws an error that carries one. JS semantics matter here: subtypes
    /// match only as strings, a non-string subtype prints with `String()`,
    /// and reading `.subtype` off a missing / null `request` throws.
    async fn process_control_request(
        &self,
        request_id: &str,
        req: Option<&Value>,
        token: CancellationToken,
    ) -> Result<Option<Value>, ReplyError> {
        let req = match req {
            None => return Err(read_prop_error("undefined", "subtype").into()),
            Some(Value::Null) => return Err(read_prop_error("null", "subtype").into()),
            Some(req) => req,
        };
        let get = |k: &str| js::prop(Some(req), k);
        let subtype = get("subtype");
        let cb = &self.shared.callbacks;
        match subtype.and_then(Value::as_str) {
            // For the machine serving this session's tools (`DZ`).
            Some(
                "remote_tool_call"
                | "remote_plumbing_call"
                | "remote_tools_probe"
                | "remote_tools_reannounce",
            ) => Ok(None),
            Some("can_use_tool") => {
                let can_use = cb
                    .can_use_tool
                    .as_ref()
                    .ok_or("canUseTool callback is not provided.")?;
                let tool = get("tool_name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let input = get("input").cloned().unwrap_or_else(|| json!({}));
                let ctx = ToolPermissionContext::from_request(request_id, req, token);
                // `toolUseID: request.tool_use_id`, whatever its type.
                let tool_use_id = get("tool_use_id").cloned();
                Ok(can_use
                    .can_use_tool(&tool, input, ctx)
                    .await
                    .map(|r| r.to_wire(tool_use_id.as_ref())))
            }
            Some("hook_callback") => {
                // `hookCallbacks` is keyed by `hook_<n>` strings.
                let id = get("callback_id");
                let hook = id
                    .and_then(Value::as_str)
                    .and_then(|id| cb.hooks.get(id))
                    .ok_or_else(|| {
                        format!("No hook callback found for ID: {}", js::to_string(id))
                    })?;
                let input = get("input").cloned().unwrap_or(Value::Null);
                let tool_use_id = get("tool_use_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                Ok(Some(hook.call(input, tool_use_id, token).await))
            }
            Some("mcp_message") => {
                let name = get("server_name");
                let server = name
                    .and_then(Value::as_str)
                    .and_then(|n| cb.sdk_mcp.lock().unwrap().get(n).cloned())
                    .ok_or_else(|| format!("SDK MCP server not found: {}", js::to_string(name)))?;
                // `kZ(message)`: `"method" in m && "id" in m && m.id !== null`.
                // The `in` operator throws on a primitive (arrays are objects).
                let message = get("message");
                let is_request = match message {
                    Some(Value::Object(m)) => {
                        m.contains_key("method") && m.get("id").is_some_and(|id| !id.is_null())
                    }
                    Some(Value::Array(_)) => false,
                    other => {
                        return Err(format!(
                            "Cannot use 'in' operator to search for 'method' in {}",
                            js::to_string(other)
                        )
                        .into());
                    }
                };
                let message = message.cloned().unwrap_or(Value::Null);
                if is_request {
                    // The SDK waits for the server's reply to this id; a
                    // server that never answers (e.g. a malformed request it
                    // drops) leaves the control request unanswered.
                    Ok(server
                        .handle(message)
                        .await
                        .map(|resp| json!({"mcp_response": resp})))
                } else {
                    let _ = server.handle(message).await;
                    Ok(Some(
                        json!({"mcp_response": {"jsonrpc": "2.0", "result": {}, "id": 0}}),
                    ))
                }
            }
            Some("elicitation") => match &cb.on_elicitation {
                Some(h) => Ok(h
                    .on_elicitation(ElicitationRequest::from_request(request_id, req, token))
                    .await),
                None => Ok(Some(json!({"action": "decline"}))),
            },
            // No `onUserDialog`: stay silent so a capable client (or the
            // CLI's park deadline) settles it.
            Some("request_user_dialog") => Ok(None),
            // Callbacks Claudius never passes (`getOAuthToken`,
            // `getHostAuthToken`, `refreshWorkSecret`).
            Some("oauth_token_refresh") => Err("getOAuthToken callback is not provided.".into()),
            Some("host_auth_token_refresh") => {
                Err("getHostAuthToken callback is not provided.".into())
            }
            Some("remote_control_work_secret") => {
                Err("refreshWorkSecret callback is not provided.".into())
            }
            // `ui_*` too (`ui_view` since SDK 0.3.352): they're served only
            // by a `uiHost`, which Claudius doesn't pass. The SDK throws this
            // one as an `ErrorWithCode` (since 0.3.327), so the reply carries
            // `error_code: "unsupported_request"`.
            _ => Err(ReplyError {
                message: format!(
                    "Unsupported control request subtype: {}",
                    js::to_string(subtype)
                ),
                code: Some("unsupported_request"),
            }),
        }
    }

    /// Stdout is done (EOF, or `read_error`): wait for the exit, then the
    /// SDK's `cleanup(cause)`: fail every pending request with the cause (or
    /// [`AgentError::QueryClosed`] without one) and end the stream with it.
    async fn on_stdout_closed(
        &self,
        tx: &mpsc::UnboundedSender<Result<Value, AgentError>>,
        read_error: Option<std::io::Error>,
    ) {
        let info = tokio::time::timeout(Duration::from_secs(5), self.wait_exit())
            .await
            .unwrap_or(ExitInfo::Unknown);
        let err = if self.shared.aborted.is_cancelled() {
            // Once aborted, the exit handler sets the exit error to `ch()`
            // whatever the exit was (SDK 0.3.352; 0.3.327's `waitForExit`
            // rejected with "Operation aborted" when the CLI exited on its
            // own), and that is never swapped for a result.
            Some(AgentError::AbortedByUser)
        } else {
            self.exit_error(read_error, info).await
        };
        self.finish_cleanup(tx, err);
    }

    /// The reader is done (`cleanup(err)`): every waiter fails with `err`
    /// (or `QueryClosed` without one), in-flight callbacks are aborted, and
    /// the stream ends with `err`.
    fn finish_cleanup(
        &self,
        tx: &mpsc::UnboundedSender<Result<Value, AgentError>>,
        err: Option<AgentError>,
    ) {
        let waiters: Vec<_> = {
            let mut pending = self.shared.pending.lock().unwrap();
            self.shared.cleaned_up.store(true, Ordering::Release);
            pending.drain().map(|(_, w)| w.tx).collect()
        };
        for w in waiters {
            let cause = err
                .as_ref()
                .map_or(AgentError::QueryClosed, AgentError::duplicate);
            let _ = w.send(Err(cause));
        }
        for (_, tok) in self.shared.inflight.lock().unwrap().values() {
            tok.cancel();
        }
        self.end_stream(tx, err);
        self.shared.closed.cancel();
    }

    /// The error the SDK's reader ends with when the host didn't abort:
    /// from the read, the exit code or the signal, swapped for the last
    /// error result's text when there was one.
    async fn exit_error(
        &self,
        read_error: Option<std::io::Error>,
        info: ExitInfo,
    ) -> Option<AgentError> {
        // Like the SDK, report the exit once stderr is drained, so its tail
        // is complete, but give up shortly after the exit (a grandchild may
        // hold the pipe open).
        let _ = tokio::time::timeout(STDERR_DRAIN_GRACE, self.shared.stderr_done.cancelled()).await;
        self.shared.stderr_cutoff.store(true, Ordering::Release);
        let raw_tail = self.stderr_tail();
        let stderr = AgentError::stderr_suffix(&stream::format_stderr_tail(&raw_tail));
        let err = match (read_error, info) {
            (Some(e), _) => AgentError::Io(e),
            (None, ExitInfo::Code(0) | ExitInfo::Unknown) => return None,
            (None, ExitInfo::Code(code)) => {
                // SDK 0.3.352: a CLI too old for `--await-initialize` says
                // why before the tail.
                let hint = if self.shared.mcp_via_initialize
                    && raw_tail.contains("unknown option '--await-initialize'")
                {
                    AWAIT_INITIALIZE_HINT
                } else {
                    ""
                };
                AgentError::ProcessExited {
                    code,
                    stderr: format!("{hint}{stderr}"),
                }
            }
            // Node has no name for it, so it reports exit code 0.
            (None, ExitInfo::Signal(signal)) if crate::signal_name(signal).is_none() => {
                return None;
            }
            (None, ExitInfo::Signal(signal)) => AgentError::ProcessKilled { signal, stderr },
        };
        Some(match self.error_result() {
            Some(result) => {
                tracing::debug!("replacing exit error with result text. Original: {err}");
                AgentError::ErrorResult(Box::new(result))
            }
            None => err,
        })
    }
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A `result`'s error text (`readMessages`): `result` itself for an
/// `is_error` success without `errors` (SDK 0.3.352; any `errors` before),
/// else the trimmed, non-blank `errors` joined with `; ` (none for a
/// `null` or missing list). (The SDK throws on a non-array `errors` or a
/// non-string entry; the CLI never sends either, and here they just don't
/// count.)
fn result_error_text(v: &Value) -> Option<Value> {
    if !v.get("is_error").is_some_and(js::truthy) {
        return None;
    }
    let errors = v.get("errors");
    if v.get("subtype").and_then(Value::as_str) == Some("success") && errors.is_none() {
        return v.get("result").cloned();
    }
    let texts: Vec<&str> = match errors {
        Some(Value::Array(errors)) => errors
            .iter()
            .filter_map(Value::as_str)
            .map(js::trim)
            .filter(|t| !t.is_empty())
            .collect(),
        _ => Vec::new(),
    };
    Some(Value::String(texts.join("; ")))
}

/// V8's `TypeError` for reading a property of `undefined` / `null`.
fn read_prop_error(of: &str, key: &str) -> String {
    format!("Cannot read properties of {of} (reading '{key}')")
}

/// A thrown control-request error: the reply's `error` text and, for the
/// SDK's `ErrorWithCode` (0.3.327: only an unsupported subtype), its
/// `error_code`.
#[derive(Debug)]
struct ReplyError {
    message: String,
    code: Option<&'static str>,
}

impl From<String> for ReplyError {
    fn from(message: String) -> Self {
        ReplyError {
            message,
            code: None,
        }
    }
}

impl From<&str> for ReplyError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

/// The fields `processPendingPermissionRequests` clears off a redelivered
/// `can_use_tool` (`{...request, server_policy_ask_only: undefined, ...}`):
/// a replayed prompt is no longer the live call those flags described.
/// 0.3.312 cleared `server_policy_ask_only`; 0.3.352 the rest.
const REDELIVERY_CLEARED: [&str; 8] = [
    "server_policy_ask_only",
    "plan_floor_ask_only",
    "org_ceiling_ask_only",
    "checked_call_ask_only",
    "ask_only_false_cause",
    "no_sandbox",
    "turn_in_own_words",
    "call_token",
];

/// A `control_request` from the CLI.
struct ControlRequest {
    value: Value,
    /// `value` with its lone surrogates kept as [`js::lone`] stand-ins, when
    /// it had any. The callbacks get `value`, where they are U+FFFD; what a
    /// reply echoes is written back from this one ([`restore_reply`]).
    faithful: Option<Value>,
    /// Part of `value` is missing ([`js::Read::cut`]): the request is
    /// answered with an error, never shown.
    cut: bool,
}

/// `line` with its lone surrogates kept, when that differs from `v`, the
/// value [`js::read`] made of it.
fn faithful(line: &str, v: &Value) -> Option<Value> {
    // Lone surrogates come as `\ud800` to `\udfff`.
    if !line.contains("\\ud") && !line.contains("\\uD") {
        return None;
    }
    js::read_lone(line)
        .ok()
        .map(|read| read.value)
        .filter(|f| f != v)
}

/// A callback's reply to `request`, with what it echoes of the request as
/// the CLI sent it: the SDK hands the callback lone surrogates and writes
/// back what it returns, so an allowed tool must not run with U+FFFD in
/// their place. The parts of `updatedInput` the callback left alone come
/// from the faithful `input`, key by key; any other string that is one of
/// the request's (an `AskUserQuestion` answer's key, a permission rule)
/// becomes the string it was read from.
fn restore_reply(reply: &Value, request: &Value, faithful: &Value) -> Value {
    let mut strings = HashMap::new();
    collect_strings(request, faithful, &mut strings);
    let input = |v: &Value| {
        let input = v.get("request").and_then(|r| r.get("input"));
        json!({"updatedInput": input})
    };
    restore(
        reply,
        Some(&input(request)),
        Some(&input(faithful)),
        &strings,
    )
}

/// Each string and key of `seen` with the one it stands for in `faithful`;
/// `None` when it stands for several.
fn collect_strings(seen: &Value, faithful: &Value, out: &mut HashMap<String, Option<String>>) {
    let mut add = |seen: &str, faithful: &str| {
        // Only a string with a U+FFFD can stand for another.
        if seen.contains('\u{fffd}') {
            out.entry(seen.to_owned())
                .and_modify(|f| {
                    if f.as_deref() != Some(faithful) {
                        *f = None;
                    }
                })
                .or_insert_with(|| Some(faithful.to_owned()));
        }
    };
    match (seen, faithful) {
        (Value::String(s), Value::String(f)) => add(s, f),
        (Value::Array(s), Value::Array(f)) => {
            for (s, f) in s.iter().zip(f) {
                collect_strings(s, f, out);
            }
        }
        // Two keys that differ only in their lone surrogates are one key in
        // `seen`: nothing pairs up then.
        (Value::Object(s), Value::Object(f)) if s.len() == f.len() => {
            for ((sk, _), (fk, _)) in s.iter().zip(f) {
                add(sk, fk);
            }
            for (s, f) in s.values().zip(f.values()) {
                collect_strings(s, f, out);
            }
        }
        _ => {}
    }
}

/// `v` with each part that equals its counterpart in `seen` taken from
/// `faithful`, and `strings` applied to the rest.
fn restore(
    v: &Value,
    seen: Option<&Value>,
    faithful: Option<&Value>,
    strings: &HashMap<String, Option<String>>,
) -> Value {
    if let (Some(seen), Some(faithful)) = (seen, faithful)
        && v == seen
    {
        return faithful.clone();
    }
    let string = |s: &String| strings.get(s).cloned().flatten().unwrap_or(s.clone());
    match v {
        Value::String(s) => Value::String(string(s)),
        Value::Array(items) => {
            fn at(v: Option<&Value>, i: usize) -> Option<&Value> {
                v?.as_array()?.get(i)
            }
            Value::Array(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| restore(item, at(seen, i), at(faithful, i), strings))
                    .collect(),
            )
        }
        Value::Object(map) => {
            // A key the request has at this place, with its value there.
            let entry = |k: &str| -> Option<(&String, &Value)> {
                let (seen, faithful) = (seen?.as_object()?, faithful?.as_object()?);
                if seen.len() != faithful.len() {
                    return None;
                }
                faithful.iter().nth(seen.keys().position(|s| s == k)?)
            };
            Value::Object(
                map.iter()
                    .map(|(k, item)| {
                        let entry = entry(k);
                        let key = entry.map_or_else(|| string(k), |(key, _)| key.clone());
                        let was = entry.map(|(_, v)| v);
                        (key, restore(item, js::prop(seen, k), was, strings))
                    })
                    .collect(),
            )
        }
        _ => v.clone(),
    }
}

/// The prompts an `initialize` reply asks the host to redeliver, in the
/// SDK's order: `pending_permission_requests`' `can_use_tool`s (each with
/// [`REDELIVERY_CLEARED`] cleared), then `pending_user_dialog_requests`'
/// `request_user_dialog`s.
/// A falsy list is skipped, and so is an entry whose `request` has another
/// subtype or isn't an object.
///
/// The SDK walks each truthy list with `for (const t of list)
/// t.request.subtype`, so a shape the CLI never sends throws a `TypeError`,
/// returned here as V8 words it, with the requests listed before it: a
/// list that isn't iterable (`e` is the minified parameter's name), an
/// entry that's `null`, or one whose `request` is missing or `null` (as it
/// always is for an entry that isn't an object, e.g. a string list's
/// characters).
fn pending_prompts(resp: &Value) -> (Vec<Value>, Option<String>) {
    const LISTS: [(&str, &str); 2] = [
        ("pending_permission_requests", "can_use_tool"),
        ("pending_user_dialog_requests", "request_user_dialog"),
    ];
    let mut out = Vec::new();
    for (key, subtype) in LISTS {
        let entries = match resp.get(key) {
            Some(list) if !js::truthy(list) => continue,
            None => continue,
            Some(Value::Array(entries)) => entries,
            Some(Value::String(_)) => return (out, Some(read_prop_error("undefined", "subtype"))),
            Some(_) => return (out, Some("e is not iterable".to_owned())),
        };
        for entry in entries {
            let request = match entry {
                Value::Null => return (out, Some(read_prop_error("null", "request"))),
                Value::Object(o) => o.get("request"),
                _ => None,
            };
            let request = match request {
                None => return (out, Some(read_prop_error("undefined", "subtype"))),
                Some(Value::Null) => return (out, Some(read_prop_error("null", "subtype"))),
                Some(request) => request,
            };
            if js::prop(Some(request), "subtype").and_then(Value::as_str) != Some(subtype) {
                continue;
            }
            let mut entry = entry.clone();
            if subtype == "can_use_tool"
                && let Some(Value::Object(r)) = entry.get_mut("request")
            {
                for key in REDELIVERY_CLEARED {
                    r.shift_remove(key);
                }
            }
            out.push(entry);
        }
    }
    (out, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redelivered_permission_requests_drop_the_cleared_fields() {
        // `processPendingPermissionRequests` sets these 8 to `undefined`
        // (SDK 0.3.352); `org_ceiling_ask_only` and `call_token` never reach
        // the ctx, so only this sees them go. The rest stays, in order.
        let mut request = Map::new();
        request.insert("subtype".into(), json!("can_use_tool"));
        request.insert("tool_name".into(), json!("Bash"));
        // Spelled out, so the test doesn't just read back the constant.
        for key in [
            "server_policy_ask_only",
            "plan_floor_ask_only",
            "org_ceiling_ask_only",
            "checked_call_ask_only",
            "ask_only_false_cause",
            "no_sandbox",
            "turn_in_own_words",
            "call_token",
        ] {
            request.insert(key.into(), json!(true));
        }
        request.insert("non_blocking".into(), json!(true));
        request.insert("server_prompt".into(), json!("x"));
        let resp = json!({
            "pending_permission_requests": [{"request_id": "p1", "request": request}],
            "pending_user_dialog_requests": [
                {"request_id": "d1", "request": {"subtype": "request_user_dialog", "call_token": "t"}}
            ],
        });
        let (out, threw) = pending_prompts(&resp);
        assert_eq!(threw, None);
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            serde_json::to_string(&json!([
                {"request_id": "p1", "request": {"subtype": "can_use_tool", "tool_name": "Bash",
                    "non_blocking": true, "server_prompt": "x"}},
                {"request_id": "d1", "request": {"subtype": "request_user_dialog", "call_token": "t"}},
            ]))
            .unwrap()
        );
    }

    fn text(v: Value) -> Option<Value> {
        result_error_text(&v)
    }

    #[test]
    fn result_error_text_follows_the_sdk() {
        // Not an error result: no text.
        assert_eq!(
            text(json!({"subtype": "success", "is_error": false, "result": "x"})),
            None
        );
        // An `is_error` success without `errors`: its `result`, any value.
        assert_eq!(
            text(json!({"subtype": "success", "is_error": true, "result": "API Error"})),
            Some(json!("API Error"))
        );
        assert_eq!(
            text(json!({"subtype": "success", "is_error": 1, "result": 42})),
            Some(json!(42))
        );
        assert_eq!(text(json!({"subtype": "success", "is_error": true})), None);
        // SDK 0.3.352: with `errors` (even `null` or empty), the errors.
        assert_eq!(
            text(
                json!({"subtype": "success", "is_error": true, "result": "r", "errors": [" a ", "", "b"]})
            ),
            Some(json!("a; b"))
        );
        assert_eq!(
            text(json!({"subtype": "success", "is_error": true, "result": "r", "errors": null})),
            Some(json!(""))
        );
        // Any other subtype: the trimmed, non-blank errors, `null` or
        // missing as none.
        assert_eq!(
            text(
                json!({"subtype": "error_during_execution", "is_error": true, "errors": ["  boom  ", " ", "two"]})
            ),
            Some(json!("boom; two"))
        );
        assert_eq!(
            text(json!({"subtype": "error_max_turns", "is_error": true})),
            Some(json!(""))
        );
        assert_eq!(
            text(
                json!({"subtype": "error_max_turns", "is_error": true, "errors": null, "result": "r"})
            ),
            Some(json!(""))
        );
    }
}
