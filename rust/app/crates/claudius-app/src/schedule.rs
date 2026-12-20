//! The Schedule route (U14c): claudius-schedule's [`ScheduleScreen`] as the
//! content area on `/<ws>/schedule`, once [`Shell::set_schedule_data`] gave
//! it data (the route draws its placeholder without). The screen is made
//! on the first frame and told each frame the route's workspace while the
//! route shows it (leaving the route unmounts the page, and another
//! workspace's `/schedule` mounts a new one); its "Chat" link goes through
//! the shell's history.

use std::sync::Arc;

use claudius_schedule::{ScheduleData, ScheduleEvent, ScheduleScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Schedule page: its data, then its screen.
#[derive(Default)]
pub(crate) struct ScheduleSlot {
    data: Option<Arc<dyn ScheduleData>>,
    screen: Option<(Entity<ScheduleScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Schedule page on `/<ws>/schedule`, over `data` (the screen
    /// is made on the next render).
    pub fn set_schedule_data(&mut self, data: Arc<dyn ScheduleData>, cx: &mut Context<Self>) {
        self.schedule = ScheduleSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Schedule page's screen, once made.
    pub fn schedule_screen(&self) -> Option<Entity<ScheduleScreen>> {
        self.schedule.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Makes the screen if it's due and tells it the route (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.schedule.data.clone() else {
        return;
    };
    let screen = match &shell.schedule.screen {
        Some((s, _)) => s.clone(),
        None => {
            let screen = cx.new(|cx| ScheduleScreen::new(data, cx));
            let sub = cx.subscribe(
                &screen,
                |this: &mut Shell, _, ev: &ScheduleEvent, cx| match ev {
                    ScheduleEvent::Navigate(url) => this.open_url(url, cx),
                    ScheduleEvent::GoBack => this.update_state(cx, |s| s.back()),
                },
            );
            shell.schedule.screen = Some((screen.clone(), sub));
            screen
        }
    };
    // The route's workspace: another workspace's `/schedule` is a new page
    // (U21p6d1). None while the guard asks about it (U21p6i3): the page
    // isn't mounted until the answer lets it through
    // (WorkspaceRedirects.tsx:183).
    let workspace = match shell.state().route() {
        Route::Workspace {
            id,
            page: WorkspacePage::Schedule,
        } if !shell.state().is_checking_workspace() => Some(id.clone()),
        _ => None,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(workspace.as_deref(), theme, cx));
}

/// CC 2.1.334 (`3e05f6df`): if the Schedule route is active and its new-job
/// form has unsaved edits, opens the discard confirmation and returns `true`
/// so the caller holds Back until confirmed.
pub(crate) fn intercept_back(shell: &mut Shell, cx: &mut Context<Shell>) -> bool {
    let on_schedule = matches!(
        shell.state().route(),
        Route::Workspace {
            page: WorkspacePage::Schedule,
            ..
        }
    ) && !shell.state().is_checking_workspace();
    if !on_schedule {
        return false;
    }
    let Some((screen, _)) = &shell.schedule.screen else {
        return false;
    };
    let screen = screen.clone();
    screen.update(cx, |s, cx| s.intercept_back(cx))
}

/// The content area on the Schedule route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .schedule
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
