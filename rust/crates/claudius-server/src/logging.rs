//! Log filter for the `claudius` binary (`tracing-subscriber` `EnvFilter`).
//!
//! * `RUST_LOG` wins when set, else [`DEFAULT_FILTER`]. A `claudius` directive
//!   is a string-prefix match, so it covers `claudius_core`,
//!   `claudius_server`, `claudius_agent` and the `claudius::*` targets of
//!   `claudius_core::log`.
//! * `CLAUDIUS_DEBUG_SESSIONS` (any non-empty value, like TS's
//!   `sessLoadDebug()`) adds `claudius::sess_load=debug`, which turns on the
//!   `[sess-load]` diagnostics without touching anything else.
//!
//! Lines go through [`claudius_agent::lines`]: a stdout that is closed, full
//! or not read neither fails nor blocks whoever logs. Hence no `println!` or
//! `eprintln!` in the server.
//!
//! Recipes are in PORT_PLAN.md (*Logging*).

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use claudius_agent::lines::{LineWriter, Lines};
use claudius_core::log;

static OUT: OnceLock<Arc<Lines>> = OnceLock::new();

/// What the server logs with no `RUST_LOG`: info and above from every
/// Claudius crate and target.
pub const DEFAULT_FILTER: &str = "claudius=info";

/// The `EnvFilter` directive string for these env values.
pub fn filter_directives(rust_log: Option<&str>, debug_sessions: Option<&str>) -> String {
    let base = rust_log
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_FILTER);
    if log::debug_sessions_enabled(debug_sessions) {
        format!("{base},{}=debug", log::SESS_LOAD)
    } else {
        base.to_owned()
    }
}

/// Install the global subscriber (stdout; ANSI colours only on a terminal,
/// so logs captured by Electron or redirected to a file stay plain text).
pub fn init() {
    use std::io::IsTerminal;
    let rust_log = std::env::var("RUST_LOG").ok();
    let debug = std::env::var("CLAUDIUS_DEBUG_SESSIONS").ok();
    let mut invalid = None;
    let filter = tracing_subscriber::EnvFilter::try_new(filter_directives(
        rust_log.as_deref(),
        debug.as_deref(),
    ))
    .unwrap_or_else(|e| {
        invalid = Some(e);
        tracing_subscriber::EnvFilter::new(filter_directives(None, debug.as_deref()))
    });
    let out = OUT
        .get_or_init(|| Lines::start("log", std::io::stdout()))
        .clone();
    // A file has no reader to wait for, so what was logged before an answer
    // is in it by the time of the answer. A disk that hangs still can't stop
    // the server.
    let wait = stdout_is_a_file().then_some(Duration::from_millis(50));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        // It would report a failed write with `eprintln!`.
        .log_internal_errors(false)
        .with_writer(move || LineWriter(out.clone(), wait))
        .init();
    if let Some(e) = invalid {
        tracing::warn!("ignoring invalid RUST_LOG ({e})");
    }
}

#[cfg(unix)]
fn stdout_is_a_file() -> bool {
    use std::os::fd::AsFd;
    let out = std::io::stdout().as_fd().try_clone_to_owned();
    out.and_then(|fd| std::fs::File::from(fd).metadata())
        .is_ok_and(|m| m.is_file())
}

#[cfg(not(unix))]
fn stdout_is_a_file() -> bool {
    false
}

/// Write what was logged so far, before the process ends.
pub fn flush() {
    if let Some(out) = OUT.get() {
        out.flush(Duration::from_millis(300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::EnvFilter;

    #[test]
    fn directives() {
        assert_eq!(filter_directives(None, None), "claudius=info");
        assert_eq!(filter_directives(Some("  "), None), "claudius=info");
        assert_eq!(filter_directives(Some("warn"), None), "warn");
        assert_eq!(
            filter_directives(None, Some("1")),
            "claudius=info,claudius::sess_load=debug"
        );
        assert_eq!(
            filter_directives(Some("claudius_agent=debug"), Some("0")),
            "claudius_agent=debug,claudius::sess_load=debug",
            "any non-empty value enables it, like `!!process.env.X`"
        );
        assert_eq!(filter_directives(None, Some("")), "claudius=info");
        for d in [
            filter_directives(None, None),
            filter_directives(None, Some("1")),
        ] {
            EnvFilter::try_new(&d).unwrap_or_else(|e| panic!("{d}: {e}"));
        }
    }
}
