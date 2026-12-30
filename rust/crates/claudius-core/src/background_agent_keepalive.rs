//! `lib/server/background-agent-keepalive.ts`: whether a session's
//! background agents still need its CLI process (CC 2.1.319 parity, "Fixed
//! `/clear` killing running commands of background agents, teammates and
//! workflows that keep running"). `/clear` leaves the old session with no
//! subscribers, and the idle reaper would then end its CLI and every agent
//! still working in it, so the reaper re-arms instead.
//!
//! - Shells, monitors and MCP tasks don't count: a runaway command with no
//!   watcher stays reapable. Nor do `ambient` tasks (live-update watchers).
//! - After [`BACKGROUND_AGENT_KEEPALIVE_MS`] without a task event the agent
//!   is presumed hung, so it can't pin a CLI process forever.

use crate::session_tasks_db::TaskEntry;

/// `NON_AGENT_TASK_TYPES`: processes, not agents.
pub const NON_AGENT_TASK_TYPES: [&str; 3] = ["local_bash", "local_monitor", "mcp_task"];

/// `BACKGROUND_AGENT_KEEPALIVE_MS`: silence after which a "running"
/// background agent is presumed hung.
pub const BACKGROUND_AGENT_KEEPALIVE_MS: i64 = 4 * 60 * 60 * 1000;

/// `isLiveBackgroundAgent(t)`. A `paused` agent counts, unlike in the
/// session's turn status.
pub fn is_live_background_agent(t: &TaskEntry) -> bool {
    t.is_backgrounded == Some(true)
        && t.ambient != Some(true)
        && !t
            .task_type
            .as_deref()
            .is_some_and(|ty| NON_AGENT_TASK_TYPES.contains(&ty))
        && matches!(t.status.as_str(), "running" | "pending" | "paused")
}

/// `hasLiveBackgroundAgent(tasks, lastTaskEventAt, now)`.
pub fn has_live_background_agent<'a>(
    tasks: impl IntoIterator<Item = &'a TaskEntry>,
    last_task_event_at: i64,
    now: i64,
) -> bool {
    now - last_task_event_at < BACKGROUND_AGENT_KEEPALIVE_MS
        && tasks.into_iter().any(is_live_background_agent)
}

/// The cases of `tests/unit/cc-parity-2.1.319-background-agent-keepalive.test.ts`
/// (its `Session.hasLiveBackgroundAgents` one is in `session.rs`).
#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000_000_000;

    fn task(status: &str, task_type: Option<&str>) -> TaskEntry {
        TaskEntry {
            status: status.into(),
            task_type: task_type.map(str::to_owned),
            is_backgrounded: Some(true),
            ..Default::default()
        }
    }

    #[test]
    fn a_running_backgrounded_agent_workflow_or_unknown_agentic_type_counts() {
        for ty in [
            Some("local_agent"),
            Some("local_workflow"),
            Some("remote_agent"),
            Some("in_process_teammate"),
            None,
        ] {
            assert!(is_live_background_agent(&task("running", ty)), "{ty:?}");
        }
        for status in ["pending", "paused"] {
            assert!(
                is_live_background_agent(&task(status, Some("local_agent"))),
                "{status}"
            );
        }
    }

    #[test]
    fn shells_monitors_and_mcp_tasks_stay_reapable() {
        for ty in ["local_bash", "local_monitor", "mcp_task"] {
            assert!(
                !is_live_background_agent(&task("running", Some(ty))),
                "{ty}"
            );
        }
    }

    #[test]
    fn foreground_ambient_and_finished_tasks_dont_count() {
        let live = task("running", Some("local_agent"));
        assert!(!is_live_background_agent(&TaskEntry {
            is_backgrounded: None,
            ..live.clone()
        }));
        assert!(!is_live_background_agent(&TaskEntry {
            ambient: Some(true),
            ..live
        }));
        for status in ["completed", "failed", "stopped", "killed"] {
            assert!(
                !is_live_background_agent(&task(status, Some("local_agent"))),
                "{status}"
            );
        }
    }

    #[test]
    fn true_while_task_events_keep_arriving() {
        let live = [task("running", Some("local_agent"))];
        assert!(has_live_background_agent(&live, NOW - 1000, NOW));
    }

    #[test]
    fn a_long_silent_agent_is_presumed_hung() {
        let live = [task("running", Some("local_agent"))];
        let at = NOW - BACKGROUND_AGENT_KEEPALIVE_MS;
        assert!(!has_live_background_agent(&live, at, NOW));
        assert!(has_live_background_agent(&live, at + 1, NOW));
    }
}
