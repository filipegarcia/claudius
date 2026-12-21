use serde_json::Value;
use thiserror::Error;

/// What the SDK's reader swaps an exit error for, and the fields it sets on
/// the swapped error (SDK 0.3.352: `lastErrorResult` `{text, apiError,
/// apiErrorCode}`, with the last result's startup fields). `None` is a field
/// the SDK leaves unset (`undefined`); a JSON `null` is set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ErrorResult {
    /// The message after `Claude Code returned an error result: `: an
    /// `is_error` success's `result` (as JS `String()` prints it) when it has
    /// no `errors`, else the trimmed, non-blank `errors` joined with `; `.
    pub text: String,
    /// `apiError`: the result's `api_error`, for a `success` result only.
    pub api_error: Option<Value>,
    /// `apiErrorCode`: the result's `api_error_code`, for a `success` result
    /// only.
    pub api_error_code: Option<Value>,
    /// `startupFailureReason`: the latest result's `startup_failure_reason`
    /// when it was an error and the reason a string.
    pub startup_failure_reason: Option<String>,
    /// `startupFailureLabelLength`: the latest result's
    /// `startup_failure_label_length`.
    pub startup_failure_label_length: Option<Value>,
}

#[derive(Debug, Error)]
pub enum AgentError {
    #[error("{0}")]
    InvalidOptions(String),

    /// The launch failed. `message` is the SDK's wording for it (see
    /// [`crate::binary::launch_error_message`]); `path` is what was
    /// launched (the binary, or a JS entry's interpreter).
    #[error("{message}")]
    Spawn {
        message: String,
        path: String,
        #[source]
        source: std::io::Error,
    },

    /// No `claude` binary was found (the SDK's default lookup failed).
    /// `platform` and `arch` use Node's names.
    #[error(
        "Native CLI binary for {platform}-{arch} not found. Reinstall @anthropic-ai/claude-agent-sdk without --omit=optional, or set options.pathToClaudeCodeExecutable."
    )]
    BinaryNotFound { platform: String, arch: String },

    /// `stderr` is everything after the code: SDK 0.3.352's
    /// `--await-initialize` hint when it applies, then `. stderr: <tail>`
    /// when the tail isn't empty.
    #[error("Claude Code process exited with code {code}{stderr}")]
    ProcessExited { code: i32, stderr: String },

    /// Only for signals Node can name: for any other, Node reports exit
    /// code 0 and the SDK no error at all.
    #[error(
        "Claude Code process terminated by signal {}{stderr}",
        signal_name(*signal).unwrap_or("unknown")
    )]
    ProcessKilled { signal: i32, stderr: String },

    /// The CLI exited with an error after a `result` reported one (or the
    /// reader threw): the SDK's reader swaps the error for the result's
    /// text. A model-less turn's result (`num_turns: 0`) keeps the error
    /// from before it.
    #[error("Claude Code returned an error result: {}", .0.text)]
    ErrorResult(Box<ErrorResult>),

    /// The CLI answered a control request with `subtype: "error"`: the SDK
    /// rejects with `Error(error)` and, when the reply's `error_code` /
    /// `refusal_cause` (0.3.352) is a lower-case code
    /// (`/^[a-z][a-z0-9_]{0,63}$/`), its `errorCode` / `refusalCause`.
    #[error("{message}")]
    ControlError {
        message: String,
        error_code: Option<String>,
        refusal_cause: Option<String>,
    },

    /// SDK 0.3.352: the host refused the session after `initialize`
    /// (`cleanup(e, {refused: true})`), here a CLI that didn't say whether it
    /// read the MCP servers sent in the request (`mcp_servers_applied`). The
    /// CLI is ended at once (`closeNow`); `initialize`, every waiting request
    /// and the stream end with it, and no held prompt is written.
    #[error("{0}")]
    Refused(String),

    /// The host aborted (`close()`): writes from then on (the SDK's `vZ()`).
    /// Requests still waiting, `initialize` included, and the stream end
    /// with [`Self::AbortedByUser`] at the CLI's exit since SDK 0.3.352
    /// (0.3.327's cleanup rejected them with this).
    #[error("Operation aborted")]
    Aborted,

    /// The end of an aborted query's stream and of the requests still
    /// waiting, at the CLI's exit (SDK 0.3.352
    /// `ch()`, set by the spawn's exit handler): whether the CLI exited on
    /// its own once stdin ended, or by the close timer's SIGTERM / SIGKILL.
    /// The forwarded abort's `error` only stops the reading.
    #[error("Claude Code process aborted by user")]
    AbortedByUser,

    /// A write after the CLI exited (or a write to its stdin failed) but
    /// before the reader ended: the transport is no longer `ready`. Prompts
    /// get it after the reader ended too.
    #[error("ProcessTransport is not ready for writing")]
    Closed,

    /// The SDK's reader threw a JS `TypeError` (V8's message), e.g. walking
    /// a malformed `pending_permission_requests` list on the `initialize`
    /// reply. The stream ends with it and every waiting request fails.
    #[error("{0}")]
    TypeError(String),

    /// A control request made once the reader ended (`cleanupPerformed`), or
    /// still waiting when the CLI went away cleanly (`ww()`).
    #[error("Query closed before response received")]
    QueryClosed,

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// The SDK's `cU`: a reply's code field when it's a string matching
/// `/^[a-z][a-z0-9_]{0,63}$/`.
pub(crate) fn reply_code(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    let mut bytes = s.bytes();
    let first = bytes.next()?;
    (first.is_ascii_lowercase()
        && s.len() <= 64
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
    .then(|| s.to_owned())
}

impl AgentError {
    /// A [`Self::ControlError`] with only a message.
    pub fn control(message: impl Into<String>) -> AgentError {
        AgentError::ControlError {
            message: message.into(),
            error_code: None,
            refusal_cause: None,
        }
    }

    /// A control error reply's `errorCode`, when it carried a valid one.
    pub fn error_code(&self) -> Option<&str> {
        match self {
            Self::ControlError { error_code, .. } => error_code.as_deref(),
            _ => None,
        }
    }

    /// A control error reply's `refusalCause` (SDK 0.3.352), when it carried
    /// a valid one: why the CLI refused the request.
    pub fn refusal_cause(&self) -> Option<&str> {
        match self {
            Self::ControlError { refusal_cause, .. } => refusal_cause.as_deref(),
            _ => None,
        }
    }

    /// The same error again, for each waiter the cleanup fails with its
    /// cause (`io::Error` isn't `Clone`; a copy keeps the message).
    pub(crate) fn duplicate(&self) -> AgentError {
        match self {
            Self::ProcessExited { code, stderr } => Self::ProcessExited {
                code: *code,
                stderr: stderr.clone(),
            },
            Self::ProcessKilled { signal, stderr } => Self::ProcessKilled {
                signal: *signal,
                stderr: stderr.clone(),
            },
            Self::ErrorResult(r) => Self::ErrorResult(r.clone()),
            Self::TypeError(message) => Self::TypeError(message.clone()),
            Self::Aborted => Self::Aborted,
            Self::AbortedByUser => Self::AbortedByUser,
            Self::Closed => Self::Closed,
            Self::QueryClosed => Self::QueryClosed,
            Self::ControlError {
                message,
                error_code,
                refusal_cause,
            } => Self::ControlError {
                message: message.clone(),
                error_code: error_code.clone(),
                refusal_cause: refusal_cause.clone(),
            },
            Self::Refused(message) => Self::Refused(message.clone()),
            Self::Io(e) => Self::Io(std::io::Error::new(e.kind(), e.to_string())),
            e => Self::control(e.to_string()),
        }
    }

    /// `. stderr: <tail>`, or nothing for an empty (already formatted) tail.
    pub(crate) fn stderr_suffix(tail: &str) -> String {
        if tail.is_empty() {
            String::new()
        } else {
            format!(". stderr: {tail}")
        }
    }
}

/// Node's `signo_string`: the name a child's `signalCode` gets. Signals Node
/// has no name for (`SIGEMT` on macOS, real-time signals on Linux) are
/// `None`.
#[cfg(unix)]
pub fn signal_name(signo: i32) -> Option<&'static str> {
    use libc::*;
    Some(match signo {
        SIGHUP => "SIGHUP",
        SIGINT => "SIGINT",
        SIGQUIT => "SIGQUIT",
        SIGILL => "SIGILL",
        SIGTRAP => "SIGTRAP",
        SIGABRT => "SIGABRT",
        SIGBUS => "SIGBUS",
        SIGFPE => "SIGFPE",
        SIGKILL => "SIGKILL",
        SIGUSR1 => "SIGUSR1",
        SIGSEGV => "SIGSEGV",
        SIGUSR2 => "SIGUSR2",
        SIGPIPE => "SIGPIPE",
        SIGALRM => "SIGALRM",
        SIGTERM => "SIGTERM",
        SIGCHLD => "SIGCHLD",
        #[cfg(any(target_os = "linux", target_os = "android"))]
        SIGSTKFLT => "SIGSTKFLT",
        SIGCONT => "SIGCONT",
        SIGSTOP => "SIGSTOP",
        SIGTSTP => "SIGTSTP",
        SIGTTIN => "SIGTTIN",
        SIGTTOU => "SIGTTOU",
        SIGURG => "SIGURG",
        SIGXCPU => "SIGXCPU",
        SIGXFSZ => "SIGXFSZ",
        SIGVTALRM => "SIGVTALRM",
        SIGPROF => "SIGPROF",
        SIGWINCH => "SIGWINCH",
        SIGIO => "SIGIO",
        #[cfg(any(target_os = "linux", target_os = "android"))]
        SIGPWR => "SIGPWR",
        #[cfg(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly"
        ))]
        SIGINFO => "SIGINFO",
        SIGSYS => "SIGSYS",
        _ => return None,
    })
}

/// Without Unix signals there's nothing to name.
#[cfg(not(unix))]
pub fn signal_name(_signo: i32) -> Option<&'static str> {
    None
}
