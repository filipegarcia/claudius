//! The transcript pills' and message-timestamp host (U33 / U05f): what
//! `ChatSurface` and `MessageList` hand `TranscriptView` for bubble
//! timestamps and the rate-limit pills/panels.
//!
//! - `useShowMessageTimestamps(cwd)` (`lib/client/useShowMessageTimestamps.ts`):
//!   the user-scope `showMessageTimestamps` (default on: `!== false`), read
//!   from `GET /api/settings?scope=user&cwd=` and updated live when the
//!   Settings page saves `Scope::User`. Passed to
//!   [`TranscriptView::set_show_timestamps`].
//! - `systemPillLevers` (`ChatSurface.tsx:2787-2795`): the active session's
//!   `model`, `effort`, and `planUsage.subscriptionType` (a restored
//!   tab's off its picture), passed to [`TranscriptView::set_levers`].
//! - `useAutoContinueAtUsageLimit(cwd)` (`lib/client/useAutoContinueAtUsageLimit.ts`):
//!   while the chat page is on screen (MessageList mounted), the user-scope
//!   `autoContinueAtUsageLimit` is read from `GET /api/settings?scope=user&cwd=`
//!   for the active workspace's root, once per mount and again when the
//!   root changes; leaving the chat forgets it (the hook's state starts
//!   `false`). The shown transcript gets it ([`TranscriptView::set_auto_continue`]):
//!   the hit panel then says "Continuing automatically at …" with a Cancel.
//! - [`PillAction`] (`TranscriptView::set_on_pill_action`):
//!   - [`PillAction::OpenUrl`]: opens the URL via [`crate::link_target::open`].
//!   - [`PillAction::CostSettings`]: navigates to `/{ws}/cost` (or `/cost`).
//!   - [`PillAction::Threshold`]: navigates to `/settings#rate-limit-warning`.
//!   - [`PillAction::SwitchToSonnet`]: `setModel("sonnet")` on the active
//!     session (a restored tab wakes for it).
//!   - [`PillAction::StepEffortDown`]: `setEffort("medium")` on the active
//!     session (a restored tab wakes for it).
//!   - [`PillAction::CancelAutoContinue`] (`MessageList.tsx:229-241`): sends
//!     `PUT /api/settings/full` `{scope: "user", cwd, patch: {set:
//!     {autoContinueAtUsageLimit: false}, unset: []}}` for the active
//!     workspace's root (none: nothing), best effort. The notice stays: the
//!     hook only reads again on a new cwd or a remount.
//!   - [`PillAction::EditAndRetry`] (`onEditAndRetry`, ChatSurface.tsx:
//!     2796-2818, U21p1): the refused prompt's text into the chat's
//!     composer as a recalled prompt
//!     ([`claudius_composer::ComposerView::inject_recalled`]): it
//!     replaces the draft, opens no menu and takes the focus. A resting
//!     tab's composer takes it too (a send wakes the tab).

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::rate_limit::{Levers, THRESHOLD_HREF};
use claudius_chat::view::{PillAction, PillActionHandler};
use claudius_client::state::ChatState;
use claudius_core::settings_patch::SettingsPatch;
use claudius_settings::{Scope, SettingsData};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Task, WeakEntity};
use serde_json::{Map, Value};

use crate::pane::{Pane, PaneId};
use crate::route::{Route, WorkspacePage};
use crate::settings::SettingsScreen;
use crate::shell::Shell;

/// The setting Cancel turns off.
pub const AUTO_CONTINUE_KEY: &str = "autoContinueAtUsageLimit";

/// The setting controlling whether bubble timestamps are always shown
/// (`useShowMessageTimestamps.ts`, default on).
pub const SHOW_TIMESTAMPS_KEY: &str = "showMessageTimestamps";

/// `OPUS_OVERLOAD_NUDGE_SONNET_TARGET` (`OpusOverloadNudgePanel.tsx:23`).
pub const SONNET_TARGET: &str = "sonnet";

/// The effort level "try /effort medium" steps down to (`ChatSurface.tsx:2795`).
pub const EFFORT_STEP_DOWN: &str = "medium";

/// The shell's half of the pills and timestamps: the settings routes, the
/// settings as last read and for which root, and the live Settings observer.
pub(crate) struct PillHost {
    data: Option<Arc<dyn SettingsData>>,
    /// The root the user settings were read for since the chat came on screen.
    read_for: Option<String>,
    enabled: bool,
    show_timestamps: bool,
    page_show_timestamps_seen: Option<bool>,
    read_task: Option<Task<()>>,
    _settings_observer: Option<Subscription>,
}

impl Default for PillHost {
    fn default() -> Self {
        Self {
            data: None,
            read_for: None,
            enabled: false,
            show_timestamps: true,
            page_show_timestamps_seen: None,
            read_task: None,
            _settings_observer: None,
        }
    }
}

/// `data.settings.autoContinueAtUsageLimit === true`; `None` when the
/// read throws instead (`settings` is `null`), which leaves the state as
/// it was.
pub fn auto_continue_of(settings: &Value) -> Option<bool> {
    if settings.is_null() {
        return None;
    }
    Some(settings.get(AUTO_CONTINUE_KEY) == Some(&Value::Bool(true)))
}

/// `data.settings.showMessageTimestamps !== false`
/// (`useShowMessageTimestamps.ts:30`); `None` when `settings` is `null`,
/// leaving the state as it was.
pub fn show_timestamps_of(settings: &Value) -> Option<bool> {
    if settings.is_null() {
        return None;
    }
    Some(settings.get(SHOW_TIMESTAMPS_KEY) != Some(&Value::Bool(false)))
}

/// Cancel's patch: `{set: {autoContinueAtUsageLimit: false}, unset: []}`.
pub fn cancel_patch() -> SettingsPatch {
    let mut set = Map::new();
    set.insert(AUTO_CONTINUE_KEY.to_owned(), Value::Bool(false));
    SettingsPatch {
        set,
        unset: Vec::new(),
        base: None,
    }
}

/// `systemPillLevers` from a session's [`ChatState`] (`ChatSurface.tsx:2787-2790`).
pub fn levers_from_state(state: &ChatState) -> Levers {
    Levers {
        model: state
            .model
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        effort: state
            .effort
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        subscription_type: state
            .plan_usage
            .get("subscriptionType")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    }
}

/// `costHref` (`SystemPill.tsx:643`): `/{workspaceId}/cost`, else `/cost`.
pub fn cost_settings_href(workspace_id: Option<&str>) -> String {
    match workspace_id {
        Some(id) => Route::page(id, WorkspacePage::Cost).path(),
        None => "/cost".to_owned(),
    }
}

impl Shell {
    /// The settings routes the pills read and write (main.rs gives the
    /// Settings page's).
    pub fn set_pill_settings(&mut self, data: Arc<dyn SettingsData>, cx: &mut Context<Self>) {
        let observer = self.pills._settings_observer.take();
        let show_timestamps = self.pills.page_show_timestamps_seen.unwrap_or(true);
        let page_show_timestamps_seen = self.pills.page_show_timestamps_seen;
        self.pills = PillHost {
            data: Some(data),
            show_timestamps,
            page_show_timestamps_seen,
            _settings_observer: observer,
            ..Default::default()
        };
        cx.notify();
    }

    /// Watches the Settings screen's saved User scope so toggling
    /// `showMessageTimestamps` updates the transcript live.
    pub(crate) fn observe_settings_for_pills(
        &mut self,
        screen: &Entity<SettingsScreen>,
        cx: &mut Context<Self>,
    ) {
        self.pills.page_show_timestamps_seen = None;
        if let Some(show) = screen
            .read(cx)
            .saved(Scope::User)
            .and_then(show_timestamps_of)
        {
            self.pills.page_show_timestamps_seen = Some(show);
            self.pills.show_timestamps = show;
        }
        self.pills._settings_observer = Some(cx.observe(screen, |this: &mut Shell, screen, cx| {
            let Some(show) = screen
                .read(cx)
                .saved(Scope::User)
                .and_then(show_timestamps_of)
            else {
                return;
            };
            if this.pills.page_show_timestamps_seen != Some(show) {
                this.pills.page_show_timestamps_seen = Some(show);
                if this.pills.show_timestamps != show {
                    this.pills.show_timestamps = show;
                    cx.notify();
                }
            }
        }));
    }

    /// `autoContinueAtUsageLimit` as the chat last read it.
    pub fn auto_continue_at_usage_limit(&self) -> bool {
        self.pills.enabled
    }

    /// `showMessageTimestamps` as the chat last read it (default on).
    pub fn show_message_timestamps(&self) -> bool {
        self.pills.show_timestamps
    }

    /// The current session's pill levers (empty when no active live/status
    /// session is mounted).
    pub fn pill_levers(&self) -> Levers {
        let Some(target) = self.active_status_target() else {
            return Levers::default();
        };
        let mut levers = Levers::default();
        target.read(&mut |state| {
            levers = levers_from_state(state);
        });
        levers
    }
}

/// What a pill of the transcript in `pane` asks of the shell.
pub(crate) fn on_pill_action(shell: WeakEntity<Shell>, pane: PaneId) -> PillActionHandler {
    Box::new(move |action, window, cx| match action.clone() {
        PillAction::OpenUrl(url) => {
            crate::link_target::open(&url, cx);
        }
        PillAction::CostSettings => {
            let shell = shell.clone();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| {
                    let workspace = match pane {
                        PaneId::Window(_) => s.pane(pane, cx).and_then(|p| p.workspace),
                        _ => s.state().route().workspace().map(str::to_owned),
                    };
                    let href = cost_settings_href(workspace.as_deref());
                    s.open_page(pane, &href, cx);
                });
            });
        }
        PillAction::Threshold => {
            let shell = shell.clone();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| {
                    s.open_page(pane, THRESHOLD_HREF, cx);
                });
            });
        }
        PillAction::SwitchToSonnet => {
            let shell = shell.clone();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| {
                    s.pane_act(
                        pane,
                        Box::new(|state, env| state.set_model(Some(SONNET_TARGET), None, env)),
                        cx,
                    );
                });
            });
        }
        PillAction::StepEffortDown => {
            let shell = shell.clone();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| {
                    s.pane_act(
                        pane,
                        Box::new(|state, env| state.set_effort(EFFORT_STEP_DOWN, false, env)),
                        cx,
                    );
                });
            });
        }
        PillAction::CancelAutoContinue => {
            let shell = shell.clone();
            cx.defer(move |cx| {
                let _ = shell.update(cx, cancel_auto_continue);
            });
        }
        PillAction::EditAndRetry(text, images) => {
            let shell = shell.clone();
            window.defer(cx, move |window, cx| {
                let _ = shell.update(cx, |s, cx| {
                    if let Some(c) = s.pane(pane, cx).and_then(|p| p.composer) {
                        c.update(cx, |c, cx| c.inject_recalled(&text, images, window, cx));
                    }
                });
            });
        }
    })
}

/// `onCancelAutoContinue`.
fn cancel_auto_continue(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.pills.data.clone() else {
        return;
    };
    // `fileLink?.cwd`: the active workspace's root.
    let Some(cwd) = shell.state.active_workspace().map(|w| w.root_path.clone()) else {
        return;
    };
    let save = data.save_patch(Scope::User, &cwd, cancel_patch());
    // Best effort: a failure leaves the setting as it is.
    cx.background_spawn(async move {
        let _ = save.await;
    })
    .detach();
}

/// On each render: the user-settings read while the chat is on screen, which
/// [`sync_pane`] hands to the transcripts.
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    if !shell.state.on_chat() {
        // MessageList unmounted: auto-continue's state goes with it, and the
        // next mount reads user settings afresh.
        if shell.pills.read_for.is_some() || shell.pills.enabled {
            shell.pills.read_for = None;
            shell.pills.enabled = false;
            shell.pills.read_task = None;
        }
        return;
    }
    // `cwd == null`: no read.
    if let Some(data) = shell.pills.data.clone()
        && let Some(cwd) = shell.state.active_workspace().map(|w| w.root_path.clone())
        && shell.pills.read_for.as_deref() != Some(cwd.as_str())
    {
        let read = data.settings(Scope::User, &cwd);
        shell.pills.read_for = Some(cwd);
        // A new root drops the read in flight (the effect's abort).
        shell.pills.read_task = Some(cx.spawn(async move |this, cx| {
            let Ok(settings) = read.await else { return };
            let auto = auto_continue_of(&settings);
            let stamps = show_timestamps_of(&settings);
            if auto.is_none() && stamps.is_none() {
                return;
            }
            this.update(cx, |this, cx| {
                let mut changed = false;
                if let Some(on) = auto
                    && this.pills.enabled != on
                {
                    this.pills.enabled = on;
                    changed = true;
                }
                if let Some(show) = stamps
                    && this.pills.show_timestamps != show
                {
                    this.pills.show_timestamps = show;
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            })
            .ok();
        }));
    }
}

/// Auto-continue and the timestamps, as read from the user settings.
pub(crate) fn settings(shell: &Shell) -> (bool, bool) {
    (shell.pills.enabled, shell.pills.show_timestamps)
}

/// Auto-continue, the timestamps and the pane's own session's levers on its
/// transcript.
pub(crate) fn sync_pane(
    shell: &Shell,
    pane: &Pane,
    view: &Entity<TranscriptView>,
    cx: &mut Context<Shell>,
) {
    let (auto, stamps) = settings(shell);
    let levers = match pane.id {
        PaneId::Main => shell.pill_levers(),
        _ => pane.read(levers_from_state).unwrap_or_default(),
    };
    view.update(cx, |v, cx| {
        v.set_auto_continue(auto, cx);
        v.set_show_timestamps(stamps, cx);
        v.set_levers(levers, cx);
    });
}
