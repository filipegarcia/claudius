//! A pop-out's own Activity rail (GF44): its chat's tasks, shells, to-dos
//! and session card with the model picker, as the TS's `variant="window"`
//! has it (`!isFocus && !isSplitPane && <BackgroundTasksPanel>`,
//! ChatSurface.tsx:3987; the split pane has none). Its preferences and the
//! status line's host facts are the shell's ([`sync`]); what it asks for
//! happens in its window.
//!
//! The notifications drawer stays the main window's: one view, one window.

use std::sync::Arc;

use claudius_chat::rate_limit::THRESHOLD_HREF;
use claudius_composer::ComposerView;
use claudius_panels::goal::GOAL_HIDDEN_KEY;
use claudius_panels::rail::{ACTIVITY_PANEL_COLLAPSED_KEY, Prefs, pref_keys};
use claudius_panels::{
    BashViewerEvent, BashViewerView, GoalBannerView, RailEvent, RailPanel, RailTarget,
};
use claudius_status::{StatusEvent, StatusHost, StatusLineView, StatusTarget};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, FocusHandle, Subscription, Window};
use gpui_kit::{IntoElement as _, ParentElement as _, StyleRefinement, Styled as _, div, px};

use crate::chat::{LiveChat, PickNotice};
use crate::chat_window::DetachedChatWindow;
use crate::pane::{Pane, PaneId};
use crate::rail::{FixtureShellRail, LiveRail};
use crate::shell::{RATE_LIMIT_KEY, Shell};
use crate::status::LiveStatus;

/// What the shell tells a pop-out's rail.
pub(crate) struct RailHost {
    status: StatusHost,
    prefs: Prefs,
    /// `claudius.goalBannerHidden`.
    goal_hidden: bool,
    /// The fixture's answers, where the main rail has any.
    fixture: Option<Arc<dyn RailTarget>>,
}

/// The pop-out's rail and what it opened.
#[derive(Default)]
pub(crate) struct WindowRail {
    live: LiveStatus,
    target: Option<Arc<dyn RailTarget>>,
    status: Option<Entity<StatusLineView>>,
    rail: Option<Entity<RailPanel>>,
    /// The session header's goal row.
    goal: Option<Entity<GoalBannerView>>,
    /// Focus mode hides it.
    shown: bool,
    bash: Option<(Entity<BashViewerView>, Subscription)>,
    restore: Option<FocusHandle>,
    _subs: Vec<Subscription>,
}

impl WindowRail {
    pub(crate) fn set_chat(&self, chat: Option<LiveChat>) {
        self.live.set_chat(chat);
    }

    pub(crate) fn changed(&self) {
        self.live.changed();
    }

    /// Tells `notice` of the picks here that aren't made.
    pub(crate) fn report_to(&self, notice: PickNotice) {
        self.live.report_to(notice);
    }

    /// The rail, while it is on screen.
    pub(crate) fn view(&self, cx: &gpui_kit::App) -> Option<Entity<RailPanel>> {
        self.rail
            .clone()
            .filter(|r| self.shown && r.read(cx).model().is_some())
    }

    /// The status line behind the session card's model picker, while the
    /// card is on screen.
    pub(crate) fn card_status(&self, cx: &gpui_kit::App) -> Option<Entity<StatusLineView>> {
        self.view(cx).and(self.status.clone())
    }

    /// The chat's status line.
    pub(crate) fn status(&self) -> Option<Entity<StatusLineView>> {
        self.status.clone()
    }

    pub(crate) fn goal(&self) -> Option<Entity<GoalBannerView>> {
        self.goal.clone()
    }

    pub(crate) fn bash(&self) -> Option<Entity<BashViewerView>> {
        self.bash.as_ref().map(|(v, _)| v.clone())
    }

    pub(crate) fn frame(&self, window: &mut Window, cx: &mut gpui_kit::App) {
        if let Some(v) = &self.status {
            v.update(cx, |v, cx| v.frame(window, cx));
        }
    }

    /// The window shows another session.
    pub(crate) fn session_changed(&mut self) {
        self.bash = None;
        self.restore = None;
    }

    /// `chat` with the rail at its right.
    pub(crate) fn beside(&self, chat: AnyElement, cx: &gpui_kit::App) -> AnyElement {
        let Some(rail) = self.view(cx) else {
            return chat;
        };
        let size = StyleRefinement::default()
            .w(px(rail.read(cx).width()))
            .h_full()
            .flex_none();
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(chat),
            )
            .child(rail.cached(size))
            .into_any_element()
    }
}

/// The shell's part of `pane`'s rail, each time the window is brought in
/// step ([`Shell::sync_detached`]).
pub(crate) fn sync(shell: &Shell, pane: &Pane, window: &mut Window, cx: &mut Context<Shell>) {
    let PaneId::Window(id) = pane.id else { return };
    let Some(view) = shell.detached_view(id) else {
        return;
    };
    let shown = shell.state().focus() == crate::nav::FocusLevel::Off;
    let host = RailHost {
        status: crate::status::host_of(shell, pane.workspace.as_deref(), pane.tab.clone(), shown),
        prefs: pref_keys()
            .into_iter()
            .filter_map(|k| shell.store().get(&k).map(|v| (k.clone(), v.to_owned())))
            .collect(),
        goal_hidden: shell.goal_prompt_hidden(),
        fixture: shell.fixture_rail(),
    };
    view.update(cx, |v, cx| v.sync_rail(host, shown, window, cx));
}

impl DetachedChatWindow {
    fn sync_rail(
        &mut self,
        host: RailHost,
        shown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme();
        if self.rail.rail.is_none() {
            self.make_rail(&host, window, cx);
        }
        if self.rail.shown != shown {
            self.rail.shown = shown;
            cx.notify();
        }
        if let Some(t) = self
            .rail
            .target
            .as_ref()
            .filter(|_| self.rail.status.is_none())
        {
            t.show(Some(self.session_id()));
        }
        if let Some(v) = &self.rail.status {
            v.update(cx, |v, cx| {
                v.set_theme(theme, cx);
                v.set_host(host.status, cx);
            });
        }
        if let Some(r) = &self.rail.rail {
            let width = f32::from(window.viewport_size().width);
            let before = r.read(cx).width();
            r.update(cx, |r, cx| {
                for key in [RATE_LIMIT_KEY, ACTIVITY_PANEL_COLLAPSED_KEY] {
                    r.sync_pref(key, host.prefs.get(key).cloned(), cx);
                }
                r.set_theme(theme, cx);
                r.set_viewport_width(width);
            });
            if r.read(cx).width() != before {
                cx.notify();
            }
        }
        if let Some(g) = &self.rail.goal {
            let size = self.chat_size();
            g.update(cx, |g, cx| {
                g.set_theme(theme, cx);
                g.set_chat_size(size, cx);
                g.sync_hidden(host.goal_hidden, cx);
            });
        }
        if let Some((v, _)) = &self.rail.bash {
            v.update(cx, |v, cx| v.set_theme(theme, cx));
        }
    }

    fn make_rail(&mut self, host: &RailHost, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.theme();
        let target: Arc<dyn RailTarget> = match (self.live_composer(), &host.fixture) {
            (Some(composer), _) => {
                let live = self.rail.live.clone();
                live.set_chat(self.live_chat().cloned());
                let target: Arc<dyn StatusTarget> = Arc::new(live.clone());
                let at = PaneId::Window(window.window_handle().window_id());
                let (shell, facts) = (self.main_shell(), host.status.clone());
                let status = crate::status::view(shell, at, target, theme, facts, cx);
                self.rail._subs.push(cx.subscribe_in(
                    &status,
                    window,
                    |this: &mut Self, _, ev: &StatusEvent, _, cx| this.on_status_event(ev, cx),
                ));
                // The picker's search field is made with the window's frame.
                self.rail._subs.push(cx.observe(&status, |this, _, cx| {
                    // The context warning follows it.
                    this.tell_shell(cx);
                    cx.notify();
                }));
                self.rail.status = Some(status);
                Arc::new(LiveRail::new(live, Some(composer)))
            }
            (None, Some(t)) => t.clone(),
            (None, None) => return,
        };
        let (status, t) = (self.rail.status.clone(), target.clone());
        let rail = cx.new(|cx| {
            let mut r = RailPanel::new(t, status, theme, host.prefs.clone(), cx);
            r.set_message_wired(true, cx);
            r
        });
        self.rail._subs.push(cx.subscribe_in(
            &rail,
            window,
            |this: &mut Self, _, ev: &RailEvent, window, cx| this.on_rail_event(ev, window, cx),
        ));
        let hidden = host.goal_hidden.then_some("1");
        let goal = cx.new(|cx| GoalBannerView::new(target.clone(), theme, hidden, cx));
        self.rail._subs.push(cx.subscribe_in(
            &goal,
            window,
            |this: &mut Self, _, ev: &RailEvent, window, cx| this.on_rail_event(ev, window, cx),
        ));
        self.rail.goal = Some(goal);
        self.rail.target = Some(target);
        self.rail.rail = Some(rail);
        cx.notify();
    }

    /// The rail reads the window's chat again.
    pub(crate) fn rail_follows_chat(&self) {
        self.rail.set_chat(self.live_chat().cloned());
    }

    fn on_status_event(&mut self, ev: &StatusEvent, cx: &mut Context<Self>) {
        let ev = ev.clone();
        self.ask_shell(
            move |s, at, window, cx| {
                s.on_status_event_in(at, &ev, window, cx);
                s.sync_detached(window, cx);
            },
            cx,
        );
    }

    fn on_rail_event(&mut self, ev: &RailEvent, window: &mut Window, cx: &mut Context<Self>) {
        let composer = |f: &dyn Fn(&mut ComposerView, &mut Window, &mut Context<ComposerView>),
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            if let Some(c) = self.composer() {
                c.update(cx, |c, cx| f(c, window, cx));
            }
        };
        match ev {
            RailEvent::Pref { key, value } => {
                let (key, value) = (key.clone(), value.clone());
                // Collapsed to its stripe, it takes another width.
                cx.notify();
                self.ask_shell(move |s, _, _, cx| s.set_rail_pref(&key, &value, cx), cx);
            }
            RailEvent::Draft(text) => composer(&|c, w, cx| c.inject(text, w, cx), window, cx),
            RailEvent::Toast(text) => {
                composer(&|c, _, cx| c.show_toast(text.clone(), cx), window, cx)
            }
            RailEvent::OpenTask(id) => {
                if let Some(t) = self.transcript() {
                    t.update(cx, |v, cx| v.open_task(id, cx));
                }
            }
            RailEvent::OpenBash(id) => self.open_bash(id, window, cx),
            RailEvent::OpenContext | RailEvent::OpenCost => {
                let name = match ev {
                    RailEvent::OpenContext => "context",
                    _ => "cost",
                };
                self.ask_shell(
                    move |s, at, window, cx| {
                        s.open_overlay_in(at, name, window, cx);
                        s.sync_detached(window, cx);
                    },
                    cx,
                );
            }
            RailEvent::OpenThreshold => {
                self.ask_shell(|s, at, _, cx| s.open_page(at, THRESHOLD_HREF, cx), cx)
            }
            RailEvent::OpenPermission(docked) => {
                if let Some(p) = self.prompts() {
                    p.focus_permission(*docked, window, cx);
                }
            }
        }
    }

    /// The output viewer of the chat's shell with that tool-use id.
    fn open_bash(&mut self, tool_use_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.rail.target.clone() else {
            return;
        };
        let mut bash = None;
        target.read(&mut |s| bash = s.background_bashes.get(tool_use_id).cloned());
        let Some(bash) = bash else { return };
        let theme = self.theme();
        let target: Arc<dyn StatusTarget> = target;
        let view = cx.new(|cx| BashViewerView::new(target, bash, theme, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this: &mut Self, _, e: &BashViewerEvent, window, cx| match e {
                BashViewerEvent::Close => this.close_bash(window, cx),
            },
        );
        if self.rail.bash.is_none() {
            self.rail.restore = window.focused(cx);
        }
        window.focus(&view.read(cx).focus_handle(), cx);
        self.rail.bash = Some((view, sub));
        cx.notify();
    }

    fn close_bash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rail.bash.take().is_some() {
            let restore = self.rail.restore.take();
            window.focus(&restore.unwrap_or_else(|| self.root_focus()), cx);
            cx.notify();
        }
    }
}

impl Shell {
    /// A rail over the fixture's transcripts for another window, where the
    /// main one has one.
    pub(crate) fn fixture_rail(&self) -> Option<Arc<dyn RailTarget>> {
        self.rail_target.as_ref()?;
        let status = self.status_target.clone()?;
        Some(FixtureShellRail::new(self.transcripts.clone(), status))
    }

    /// A pop-out's rail wrote a preference, which the main rail shares.
    fn set_rail_pref(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if key == ACTIVITY_PANEL_COLLAPSED_KEY {
            self.set_activity_panel_collapsed(value == "1", cx);
        } else if key == GOAL_HIDDEN_KEY {
            self.set_goal_banner_hidden(value == "1", cx);
        } else {
            self.store.set(key, value);
        }
    }

    /// The status line whose model picker `pane`'s session card shows.
    pub(crate) fn window_card_status(
        &self,
        pane: PaneId,
        cx: &gpui_kit::App,
    ) -> Option<Entity<StatusLineView>> {
        let PaneId::Window(id) = pane else {
            return None;
        };
        self.detached_view(id)?.read(cx).rail.card_status(cx)
    }
}
