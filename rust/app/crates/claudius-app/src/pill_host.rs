//! The transcript pills' host (U33): what `MessageList` hands the
//! rate-limit panels.
//!
//! - `useAutoContinueAtUsageLimit(cwd)` (`lib/client/useAutoContinueAtUsageLimit.ts`):
//!   while the chat page is on screen (MessageList mounted), the user-scope
//!   `autoContinueAtUsageLimit` is read from `GET /api/settings?scope=user&cwd=`
//!   for the active workspace's root, once per mount and again when the
//!   root changes; leaving the chat forgets it (the hook's state starts
//!   `false`). The shown transcript gets it ([`TranscriptView::set_auto_continue`]):
//!   the hit panel then says "Continuing automatically at …" with a Cancel.
//! - `onCancelAutoContinue` (`MessageList.tsx:229-241`): Cancel sends
//!   `PUT /api/settings/full` `{scope: "user", cwd, patch: {set:
//!   {autoContinueAtUsageLimit: false}, unset: []}}` for the active
//!   workspace's root (none: nothing), best effort. The notice stays: the
//!   hook only reads again on a new cwd or a remount (claudius-chat's
//!   `auto_continue_shows_its_notice_and_cancel_asks_the_host_to_turn_it_off`).
//!
//! The pills' other actions (the upgrade links, "cost settings", "change
//! the threshold", the burn-down chips) aren't handled yet (U33b).

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::view::{PillAction, PillActionHandler};
use claudius_core::settings_patch::SettingsPatch;
use claudius_settings::{Scope, SettingsData};
use gpui_kit::{AppContext as _, Context, Task, WeakEntity};
use serde_json::{Map, Value};

use crate::shell::Shell;

/// The setting Cancel turns off.
pub const AUTO_CONTINUE_KEY: &str = "autoContinueAtUsageLimit";

/// The shell's half of the pills: the settings routes, the setting as
/// last read and for which root.
#[derive(Default)]
pub(crate) struct PillHost {
    data: Option<Arc<dyn SettingsData>>,
    /// The root the setting was read for since the chat came on screen.
    read_for: Option<String>,
    enabled: bool,
    read_task: Option<Task<()>>,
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

/// Cancel's patch: `{set: {autoContinueAtUsageLimit: false}, unset: []}`.
pub fn cancel_patch() -> SettingsPatch {
    let mut set = Map::new();
    set.insert(AUTO_CONTINUE_KEY.to_owned(), Value::Bool(false));
    SettingsPatch {
        set,
        unset: Vec::new(),
    }
}

impl Shell {
    /// The settings routes the pills read and write (main.rs gives the
    /// Settings page's).
    pub fn set_pill_settings(&mut self, data: Arc<dyn SettingsData>, cx: &mut Context<Self>) {
        self.pills = PillHost {
            data: Some(data),
            ..Default::default()
        };
        cx.notify();
    }

    /// `autoContinueAtUsageLimit` as the chat last read it.
    pub fn auto_continue_at_usage_limit(&self) -> bool {
        self.pills.enabled
    }
}

/// What a transcript's pill asks of the shell.
pub(crate) fn on_pill_action(shell: WeakEntity<Shell>) -> PillActionHandler {
    Box::new(move |action, _window, cx| {
        if let PillAction::CancelAutoContinue = action {
            let shell = shell.clone();
            cx.defer(move |cx| {
                let _ = shell.update(cx, cancel_auto_continue);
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

/// On each render: the read while the chat is on screen, and the shown
/// transcript's notice.
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.pills.data.clone() else {
        return;
    };
    if !shell.state.on_chat() {
        // MessageList unmounted: its state goes with it.
        if shell.pills.read_for.is_some() || shell.pills.enabled {
            shell.pills.read_for = None;
            shell.pills.enabled = false;
            shell.pills.read_task = None;
        }
        return;
    }
    // `cwd == null`: no read.
    if let Some(cwd) = shell.state.active_workspace().map(|w| w.root_path.clone())
        && shell.pills.read_for.as_deref() != Some(cwd.as_str())
    {
        let read = data.settings(Scope::User, &cwd);
        shell.pills.read_for = Some(cwd);
        // A new root drops the read in flight (the effect's abort).
        shell.pills.read_task = Some(cx.spawn(async move |this, cx| {
            let Ok(settings) = read.await else { return };
            let Some(on) = auto_continue_of(&settings) else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.pills.enabled != on {
                    this.pills.enabled = on;
                    cx.notify();
                }
            })
            .ok();
        }));
    }
    let on = shell.pills.enabled;
    if let Some(view) = shown_view(shell) {
        view.update(cx, |v, cx| v.set_auto_continue(on, cx));
    }
}

fn shown_view(shell: &Shell) -> Option<gpui_kit::Entity<TranscriptView>> {
    shell.chat_view(&shell.chat_tab()?)
}
