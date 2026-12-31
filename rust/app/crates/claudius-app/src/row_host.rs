//! The transcript rows' host (U27): what `ChatSurface` hands
//! `MessageList` for the working row's tips and the prompts' actions, and
//! where their actions go.
//!
//! - The tips' context ([`TipContext`], `ChatSurface.tsx:2725-2735`): the
//!   route's workspace's open tabs (`openTabs.length`), the plan-mode
//!   latch against the workspace's default mode, the launch count
//!   (`useStartupCount`, bumped once per shell as the module bumps it once
//!   per page load) and the two stored maps (`useTipDismissals`,
//!   `useTipLastShown`), all in the shell's `localStorage` (`store.rs`).
//! - The actions ([`RowAction`]): a tip's command is `handleSend` (the
//!   composer's own send path, as the status line's Compact), × and a
//!   cooldown tip's record write the store, the status link opens the
//!   browser, a fork opens `/?session=<id>` (the chat mounts anew on it)
//!   and a failed one is the chat's toast.

use claudius_chat::TranscriptView;
use claudius_chat::tips::{self, TipContext};
use claudius_chat::view::{RowAction, RowActionHandler};
use gpui_kit::{Context, Entity, WeakEntity};
use serde_json::Value;

use crate::shell::Shell;

/// The shell's part.
#[derive(Default)]
pub(crate) struct RowHost {
    /// The launch was counted (`bumped`, the module-level guard).
    bumped: bool,
    /// `planModeUsed` and the session it latched for
    /// (`planModeLatchSessionId`).
    plan: Option<(Option<String>, bool)>,
}

/// `ChatSurface`'s plan-mode latch (`ChatSurface.tsx:404-411`): a new
/// session starts it at whether its mode is plan; within one it turns on
/// once the mode is seen as plan, and stays on.
pub fn plan_mode_used(
    latch: &mut Option<(Option<String>, bool)>,
    session: Option<&str>,
    mode_is_plan: bool,
) -> bool {
    match latch {
        Some((s, used)) if s.as_deref() == session => {
            *used |= mode_is_plan;
            *used
        }
        _ => {
            *latch = Some((session.map(str::to_owned), mode_is_plan));
            mode_is_plan
        }
    }
}

/// `!!activeWorkspace?.defaults?.permissionMode`.
pub fn has_default_mode(extra: &serde_json::Map<String, Value>) -> bool {
    extra
        .get("defaults")
        .and_then(|d| d.get("permissionMode"))
        .is_some_and(claudius_agent::js::truthy)
}

/// Hands the bound transcript view its tips' context.
pub(crate) fn sync(shell: &mut Shell, view: &Entity<TranscriptView>, cx: &mut Context<Shell>) {
    if !shell.row_host.bumped {
        shell.row_host.bumped = true;
        let next = tips::bumped_startup_count(shell.store.get(tips::STARTUP_COUNT_KEY));
        shell.store.set(tips::STARTUP_COUNT_KEY, &next);
    }
    let state = shell.state();
    let workspace = state.route().workspace().map(str::to_owned);
    let open_tabs = workspace
        .as_deref()
        .and_then(|w| state.strip(w))
        .map_or(0, |s| s.tabs().len());
    let default_mode = workspace
        .as_deref()
        .and_then(|id| state.workspaces().iter().find(|w| w.id == id))
        .is_some_and(|w| has_default_mode(&w.extra));
    let live = shell.live_chat().is_none_or(|c| !c.is_resting());
    let (session, plan) = match shell.live_chat().filter(|c| !c.is_resting()) {
        Some(chat) => {
            let s = chat.state();
            let plan = s.permission_mode.as_ref().and_then(Value::as_str) == Some("plan");
            (s.session_id.clone(), plan)
        }
        None => (None, false),
    };
    let used = plan_mode_used(&mut shell.row_host.plan, session.as_deref(), plan);
    let ctx = TipContext {
        open_tabs,
        plan_mode_nudge_eligible: used && !default_mode,
        startup_count: tips::read_startup_count(shell.store.get(tips::STARTUP_COUNT_KEY)),
        last_shown_at: tips::read_last_shown(shell.store.get(tips::LAST_SHOWN_KEY)),
        dismissed: tips::read_dismissals(shell.store.get(tips::DISMISSALS_KEY)),
    };
    let rate_limit_pct = shell.rate_limit_warning_pct();
    view.update(cx, |v, cx| {
        v.set_rate_limit_warning_pct(rate_limit_pct, cx);
        v.set_tip_context(ctx, cx);
        v.set_row_actions_enabled(live, cx);
        v.set_workspace_id(workspace, cx);
    });
}

/// Where a tab's row actions go. The shell's part runs after the view's
/// click (`defer`), outside the view's update.
pub(crate) fn on_row_action(shell: WeakEntity<Shell>) -> RowActionHandler {
    Box::new(move |action, window, cx| {
        let shell = shell.clone();
        match action.clone() {
            RowAction::RunCommand(cmd) => {
                let Some(window) = window else { return };
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |s, cx| {
                        if s.live_chat().is_some_and(|c| c.is_resting()) {
                            return;
                        }
                        if let Some(c) = s.composer() {
                            c.update(cx, |c, cx| c.send_from_page(&cmd, window, cx));
                        }
                    });
                });
            }
            RowAction::DismissTip(id) => cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| {
                    if s.live_chat().is_some_and(|c| c.is_resting()) {
                        return;
                    }
                    let key = tips::DISMISSALS_KEY;
                    match tips::dismissed_with(s.store.get(key), &id) {
                        Some(v) => s.store.set(key, &v),
                        None => s.store.remove(key),
                    }
                    cx.notify();
                });
            }),
            RowAction::TipShown { id, startup_count } => cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| {
                    if s.live_chat().is_some_and(|c| c.is_resting()) {
                        return;
                    }
                    let key = tips::LAST_SHOWN_KEY;
                    if let Some(v) = tips::record_shown(s.store.get(key), &id, startup_count) {
                        s.store.set(key, &v);
                        cx.notify();
                    }
                });
            }),
            RowAction::OpenUrl(url) => {
                if shell
                    .read_with(cx, |s, _| s.live_chat().is_some_and(|c| c.is_resting()))
                    .unwrap_or(false)
                {
                    return;
                }
                crate::link_target::open(&url, cx);
            }
            RowAction::Navigate(href) => cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| {
                    if s.live_chat().is_some_and(|c| c.is_resting()) {
                        return;
                    }
                    // `router.push("/?session=<id>")` leaves the chat page
                    // for the root, which sends it back to the workspace:
                    // the chat mounts anew and boots from the URL, as the
                    // composer's `Host::Navigate` does it.
                    if href.split(['?', '#']).next() == Some("/") {
                        s.chat = None;
                        s.page_gone();
                    }
                    s.open_url(&href, cx)
                });
            }),
            RowAction::JumpToSession(session_id) => cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| {
                    if s.live_chat().is_some_and(|c| c.is_resting()) {
                        return;
                    }
                    s.update_state(cx, |st| st.select_tab(&session_id));
                });
            }),
            RowAction::Toast(text) => cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| {
                    if s.live_chat().is_some_and(|c| c.is_resting()) {
                        return;
                    }
                    if let Some(c) = s.composer() {
                        c.update(cx, |c, cx| c.show_toast(text, cx));
                    }
                });
            }),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_plan_mode_latch_holds_for_its_session_and_resets_with_another() {
        let mut latch = None;
        assert!(!plan_mode_used(&mut latch, Some("a"), false));
        assert!(plan_mode_used(&mut latch, Some("a"), true));
        assert!(plan_mode_used(&mut latch, Some("a"), false), "stays on");
        // A new session starts at its own mode.
        assert!(!plan_mode_used(&mut latch, Some("b"), false));
        assert!(plan_mode_used(&mut latch, None, true));
        assert!(plan_mode_used(&mut latch, None, false));
    }

    #[test]
    fn a_default_mode_is_a_truthy_defaults_permission_mode() {
        let m = |v: Value| v.as_object().unwrap().clone();
        assert!(has_default_mode(&m(
            json!({"defaults": {"permissionMode": "plan"}})
        )));
        assert!(!has_default_mode(&m(
            json!({"defaults": {"permissionMode": ""}})
        )));
        assert!(!has_default_mode(&m(json!({"defaults": {}}))));
        assert!(!has_default_mode(&m(json!({}))));
    }
}
