//! The rail's links (U28a): what `BackgroundTasksPanel`'s callbacks do in
//! ChatSurface, for the [`RailEvent`]s the shell's rail-event arm doesn't
//! answer itself.
//!
//! - [`RailEvent::OpenTask`]: "Earlier in this session" → Open
//!   (`openTaskInTranscript`): the shown chat's transcript opens that
//!   Agent call's Task card and scrolls to it
//!   ([`claudius_chat::TranscriptView::open_task`]).
//! - [`RailEvent::OpenBash`]: a shell row's command (`onOpenBash` →
//!   `setOpenBash`): the output viewer, claudius-panels'
//!   [`BashViewerView`], over the live chat the rail reads. Drawn over the
//!   window under the overlays (ChatSurface mounts `BashViewer` before
//!   them), modal, focused while open; closing it gives the focus back.
//!   It belongs to the tab it was opened on and shows only while that tab
//!   is the chat route's.
//! - [`RailEvent::OpenPermission`]: the waiting permission's prompt, or the
//!   docked card, takes the focus.
//! - [`RailEvent::OpenContext`]: the context bar (`onOpenContext`,
//!   `setOverlay("context")`): the `/context` overlay (U10b1).
//! - [`RailEvent::OpenCost`]: the plan usage card's "Details" button and
//!   the session card's metrics row (`setOverlay("cost")`): the `/cost`
//!   overlay (U10d2, U28b).
//! - [`RailEvent::OpenThreshold`]: the plan usage card's "change threshold":
//!   Settings, at its rate-limit section (GF288).

use claudius_chat::rate_limit::THRESHOLD_HREF;
use claudius_panels::{BashViewerEvent, BashViewerView, RailEvent};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, IntoElement as _, Subscription,
    Window,
};

use crate::shell::Shell;

/// The shell's open output viewer.
#[derive(Default)]
pub(crate) struct BashViewerSlot {
    /// The tab it was opened on, the view, its close subscription.
    open: Option<(String, Entity<BashViewerView>, Subscription)>,
    /// The focus to give back when it closes.
    restore: Option<FocusHandle>,
}

/// The rail's links: `OpenTask`, `OpenBash`, `OpenContext`, `OpenCost`
/// (the others are the shell's own arms).
pub(crate) fn on_link(
    shell: &mut Shell,
    ev: &RailEvent,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    match ev {
        RailEvent::OpenTask(id) => {
            shell.open_task_in_transcript(id, cx);
        }
        RailEvent::OpenBash(id) => shell.open_bash(id, window, cx),
        RailEvent::OpenContext => {
            shell.open_named_overlay("context", window, cx);
        }
        RailEvent::OpenCost => {
            shell.open_named_overlay("cost", window, cx);
        }
        RailEvent::OpenThreshold => shell.open_url(THRESHOLD_HREF, cx),
        RailEvent::OpenPermission(docked) => {
            if let Some(p) = shell.prompt_tab().and_then(|t| shell.chat_prompts(&t)) {
                p.focus_permission(*docked, window, cx);
            }
        }
        RailEvent::Pref { .. } | RailEvent::Draft(_) | RailEvent::Toast(_) => {}
    }
}

impl Shell {
    /// `openTaskInTranscript(toolUseId)`: the shown chat's Task card for
    /// that Agent call opens and comes into view; whether it was on the
    /// list.
    pub fn open_task_in_transcript(&mut self, tool_use_id: &str, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.chat_tab().and_then(|t| self.chat_view(&t)) else {
            return false;
        };
        view.update(cx, |v, cx| v.open_task(tool_use_id, cx))
    }

    /// `setOpenBash(b)`: the output viewer of the live chat's shell with
    /// that tool-use id (none open when the chat has no such shell).
    pub fn open_bash(&mut self, tool_use_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.live_rail_target() else {
            return;
        };
        let Some(tab) = self.chat_tab() else { return };
        let mut bash = None;
        target.read(&mut |s| bash = s.background_bashes.get(tool_use_id).cloned());
        let Some(bash) = bash else { return };
        let theme = self.theme;
        let view = cx.new(|cx| BashViewerView::new(target, bash, theme, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this: &mut Shell, _, e: &BashViewerEvent, window, cx| match e {
                BashViewerEvent::Close => this.close_bash_viewer(window, cx),
            },
        );
        // A second open replaces the first; the focus to give back is what
        // had it before the first.
        if self.bash_viewer.open.is_none() {
            self.bash_viewer.restore = window.focused(cx);
        }
        window.focus(&view.read(cx).focus_handle(), cx);
        self.bash_viewer.open = Some((tab, view, sub));
        cx.notify();
    }

    /// The output viewer, while it's open on the shown chat.
    pub fn bash_viewer(&self) -> Option<Entity<BashViewerView>> {
        let (tab, view, _) = self.bash_viewer.open.as_ref()?;
        (self.chat_tab().as_deref() == Some(tab.as_str())).then(|| view.clone())
    }

    /// `setOpenBash(null)`: closes the viewer and gives the focus back.
    pub fn close_bash_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bash_viewer.open.take().is_none() {
            return;
        }
        let restore = self
            .bash_viewer
            .restore
            .take()
            .unwrap_or_else(|| self.focus.clone());
        window.focus(&restore, cx);
        cx.notify();
    }
}

/// The open viewer follows the shell's theme.
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let theme = shell.theme;
    if let Some((_, v, _)) = &shell.bash_viewer.open {
        v.update(cx, |v, cx| v.set_theme(theme, cx));
    }
}

/// The open viewer, over the whole window, while its tab is shown.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell.bash_viewer().map(|v| v.into_any_element())
}
