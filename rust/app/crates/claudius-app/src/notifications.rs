//! The notifications center (U15a) in the shell: claudius-notifications'
//! [`NotificationCenter`] (`NotificationsProvider` with the drawer it
//! draws), once [`Shell::set_notifications_data`] gave it data.
//!
//! - It is made on the first frame and told each frame what the page knows
//!   ([`Host`]): the active workspace, the session on screen (the chat
//!   route's tab), whether the window is attended (active), the names.
//! - The session on screen and the strip whose tabs it reads are the chat
//!   route's ([`crate::state::ShellState::chat_workspace`], U21p6i12): the
//!   TS reads the URL's `?session=`, which the route's `ChatSurface` binds,
//!   and `ChatSurface` reads its own strip, where the store's workspace
//!   (`activeId`) may be another one (another client's delete, U21p6i8, or
//!   select, U21p6i10). `markSessionRead` still reads the store's
//!   (`activeId`, NotificationsProvider.tsx:479-481). Off the chat route
//!   there is none (U21p6i16), as in the TS, whose `useActiveSessionId`
//!   drops the bound session once the page changes (U21p6i17).
//! - The drawer sits in the chat's right rail, under the plan usage card
//!   (`BackgroundTasksPanel`'s `data-pane-name="notifications"`).
//! - The badges read its one state map: the workspace tiles
//!   (`counts[w.id]`), the tabs (`unreadBySession`), the narrow window's
//!   hamburger (every workspace but the active one), the drawer header, and
//!   the Sessions page's rows (`unreadBySessionByWorkspace[id]`, U15a1:
//!   handed to the page when made, which observes it; no second stream).
//! - `markSessionRead` runs where `ChatSurface` runs it: when the session
//!   on screen changes (a tab click, a jump, boot), when a tab closes, and
//!   when the window regains attention.
//! - Its jumps navigate: a session's chat (in its workspace), a finished
//!   run's Schedule page.
//! - The tile menu's "Clear N notifications" and the status line's "Send
//!   test notification" go through it (`markAllRead`, the OS seam).
//!
//! OS notifications and the dock badge are U15b's: [`Shell::set_os_notifier`]
//! is where it plugs in ([`claudius_notifications::os`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use claudius_notifications::os::NotifyState;
use claudius_notifications::state::{Jump, badge_label, tab_badge_title};
use claudius_notifications::{
    CenterEvent, Host, NoOsNotifier, NotificationCenter, NotificationsData, OsNotifier,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Subscription, div, px,
};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// What the last frame saw, for the `markSessionRead` triggers.
#[derive(Clone, Debug, Default, PartialEq)]
struct Seen {
    /// The store's workspace (`activeId`): `markSessionRead` reads it, so
    /// `ChatSurface`'s effect runs again when it moves (its deps,
    /// ChatSurface.tsx:1136).
    workspace: Option<String>,
    /// The chat route's workspace, whose strip `session` and `tabs` are
    /// (U21p6i12).
    chat: Option<String>,
    session: Option<String>,
    /// The sessions the user is in outside the main pane, each with its
    /// workspace: the focused split pane's, the active pop-out's (GF50).
    beside: Vec<(String, String)>,
    tabs: Vec<String>,
    attending: bool,
}

/// The shell's notifications center: its data, the OS seam, then the
/// center.
#[derive(Default)]
pub(crate) struct NotificationsSlot {
    data: Option<Arc<dyn NotificationsData>>,
    os: Option<Arc<dyn OsNotifier>>,
    center: Option<Entity<NotificationCenter>>,
    seen: Seen,
    /// When [`seen_inactive`] last read the counts.
    seen_at: Option<std::time::Instant>,
    /// The stale workspaces the list was last re-read for
    /// (`refetchedForStaleRef`).
    refetched_for_stale: String,
    /// The center's `stateVersion` as last seen.
    version: f64,
    _subs: Vec<Subscription>,
}

impl Shell {
    /// Starts the notifications center over `data`, made as soon as this
    /// update is over: a covered window has no render to wait for.
    pub fn set_notifications_data(
        &mut self,
        data: Arc<dyn NotificationsData>,
        cx: &mut Context<Self>,
    ) {
        let os = self.notifications.os.take();
        self.notifications = NotificationsSlot {
            data: Some(data),
            os,
            ..Default::default()
        };
        let shell = cx.entity().downgrade();
        cx.defer(move |cx| {
            shell.update(cx, sync).ok();
        });
        cx.notify();
    }

    /// The center changed (a new state, a row): the badge and the window's
    /// title follow, and with a new `stateVersion` the chat reads its
    /// sessions again, for its tabs' dots (ChatSurface.tsx:1331-1336).
    fn center_changed(&mut self, center: &Entity<NotificationCenter>, cx: &mut Context<Self>) {
        crate::os_notifications::center_changed(self, center, cx);
        let version = center.read(cx).unread().state_version();
        if version != self.notifications.version {
            self.notifications.version = version;
            if version != 0. {
                self.refresh_chat_sessions(cx);
            }
        }
        cx.notify();
    }

    /// Where OS notifications go (U15b); none until set. Set it before the
    /// data.
    pub fn set_os_notifier(&mut self, os: Arc<dyn OsNotifier>) {
        self.notifications.os = Some(os);
    }

    /// The center, once made.
    pub fn notification_center(&self) -> Option<Entity<NotificationCenter>> {
        self.notifications.center.clone()
    }

    /// `markAllRead(id)` (the tile menu's "Clear N notifications").
    pub(crate) fn clear_notifications(&mut self, workspace_id: &str, cx: &mut Context<Self>) {
        if let Some(c) = self.notifications.center.clone() {
            c.update(cx, |c, cx| c.clear_workspace(workspace_id, cx));
        }
    }

    /// "Send test notification": the OS seam (the TS's desktop bridge).
    pub(crate) fn send_test_notification(&self, title: &str, body: &str, cx: &Context<Self>) {
        match &self.notifications.center {
            Some(c) => {
                c.read(cx).send_test(title, body);
            }
            None => {
                if let Some(os) = &self.notifications.os {
                    os.test(title, body);
                }
            }
        }
    }

    /// Whether `session_id` is the tab on screen (`id === session.sessionId`):
    /// the chat route's strip, the one drawn and clicked (U21p6i12).
    pub(crate) fn is_active_tab(&self, session_id: &str) -> bool {
        let state = self.state();
        state
            .chat_workspace()
            .and_then(|w| state.strip(&w.id))
            .and_then(|s| s.shown())
            == Some(session_id)
    }

    /// Marks `session_id` read in the active workspace's notification center
    /// (`notifications.markSessionRead(id)`). The center's cheap exit makes it
    /// a no-op when the session has nothing to clear.
    pub(crate) fn mark_session_read(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if let Some(c) = self.notifications.center.clone() {
            c.update(cx, |c, cx| c.mark_session_read(session_id, cx));
            // If this session's tab is also dropped before the next frame
            // (e.g. `clear_confirmed`), don't let `sync`'s closed-tab diff
            // fire a duplicate `mark_session_read` before the counts update
            // arrives.
            self.notifications.seen.tabs.retain(|t| t != session_id);
        }
    }

    /// A click on the tab already on screen (U15a3): `onSelect`'s
    /// `markSessionRead(id)` (ChatSurface.tsx:2366-2373, from the tab's
    /// button, SessionTabs.tsx:770-777). The center's cheap exit makes it
    /// nothing when the session has nothing to clear. A click that switches
    /// is read by [`sync`] when the session on screen changes.
    pub(crate) fn mark_tab_read(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.mark_session_read(session_id, cx);
    }

    /// Brings `session` forward where it is already shown beside the main
    /// chat: its own window, or the split pane, which only takes the focus
    /// (as `claudius:jump-to-session` does).
    fn show_where_it_is(&mut self, ws: &str, session: &str, cx: &mut Context<Self>) -> bool {
        if let Some(entry) = self.detached_chats.get(session).cloned()
            && entry
                .window
                .update(cx, |_, w, _| w.activate_window())
                .is_ok()
        {
            return true;
        }
        let here = self.state.on_chat()
            && self.state.chat_workspace().is_some_and(|w| w.id == ws)
            && self.split_open()
            && self.split_session_id().as_deref() == Some(session);
        if here {
            self.focus_pane(crate::split_view::SplitPaneId::Split, cx);
        }
        here
    }

    fn on_center_event(&mut self, ev: &CenterEvent, cx: &mut Context<Self>) {
        match ev {
            CenterEvent::Jump(jump) => {
                let ws = self.state.active_workspace().map(|w| w.id.clone());
                // A finished run's row is a `window.location.assign`
                // (notification-jump.ts:73): a new document that keeps
                // the workspace (U21p6b4, U21p6b5) and mounts the Schedule
                // page on the run (U15a4). Another workspace's (:79, :81)
                // moves the selection, which stops what the Workspace page
                // left (U21p6b3) and renews the page; a session's is its
                // chat (the TS's in-place event or `router.push`).
                let Some(route) = jump_route(jump, ws.as_deref()) else {
                    return;
                };
                let session = match &route {
                    Route::Workspace {
                        id,
                        page: WorkspacePage::Chat { session: Some(s) },
                    } => Some((id.clone(), s.clone())),
                    _ => None,
                };
                if let Some((ws, sid)) = &session
                    && self.show_where_it_is(ws, sid, cx)
                {
                    return;
                }
                if matches!(jump, Jump::Path(_)) {
                    self.document_load(cx);
                }
                self.navigate(route, cx);
                if let Some((ws, sid)) = &session {
                    crate::deep_links::switch_mounted(self, ws, sid, cx);
                }
            }
            // The desktop is the bridge: there is no browser prompt.
            CenterEvent::RequestPermission => {}
        }
    }
}

/// Where a jump lands natively: the page its path names in the row's
/// workspace (a `Jump::Workspace`) or the store's: a session's chat
/// (`/?session=`), a finished run's Schedule page on that run
/// (`/schedule?job=&run=`, U15a4). A session of the store's workspace is its
/// chat from anywhere, as the TS's `jumpTo` now does off the chat (a
/// `router.push`, U21p6i18; on that chat the event switches it in place,
/// which the route change does here).
pub fn jump_route(jump: &Jump, active: Option<&str>) -> Option<Route> {
    let page_of = |path: &str| {
        WorkspacePage::from_inner(path).unwrap_or(WorkspacePage::Chat { session: None })
    };
    match jump {
        Jump::Workspace { workspace, path } => Some(Route::page(workspace, page_of(path))),
        Jump::Path(path) => Some(Route::page(active?, page_of(path))),
        Jump::Session(s) => Some(Route::page(
            active?,
            WorkspacePage::Chat {
                session: Some(s.clone()),
            },
        )),
        Jump::Nothing => None,
    }
}

/// The window shows again without the focus: the provider's counts are read
/// for that too (GF837), once if the focus follows.
pub(crate) fn seen_inactive(shell: &mut Shell, cx: &mut Context<Shell>) {
    shell.notifications.seen_at = Some(cx.background_executor().now());
    if let Some(center) = shell.notifications.center.clone() {
        center.update(cx, |c, cx| c.refresh_counts(cx));
    }
}

/// Makes the center if it's due, tells it the page, runs the
/// `markSessionRead` triggers and hands the drawer to the rail.
///
/// Each frame, and when the window is activated, left, hidden or shown.
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.notifications.data.clone() else {
        return;
    };
    let center = match &shell.notifications.center {
        Some(c) => c.clone(),
        None => {
            let os = shell
                .notifications
                .os
                .clone()
                .unwrap_or_else(|| Arc::new(NoOsNotifier));
            let center = cx.new(|cx| NotificationCenter::new(data, os, cx));
            shell.notifications._subs = vec![
                cx.observe(&center, |this: &mut Shell, center, cx| {
                    this.center_changed(&center, cx)
                }),
                cx.subscribe(&center, |this: &mut Shell, _, ev: &CenterEvent, cx| {
                    this.on_center_event(ev, cx)
                }),
            ];
            shell.notifications.center = Some(center.clone());
            // The Sessions page reads the same map (U15a1).
            crate::sessions::view::follow_notifications(shell, &center, cx);
            center
        }
    };
    let state = shell.state();
    let workspace = state.active_workspace().map(|w| w.id.clone());
    // The session on screen is the chat route's (U21p6i12): the TS reads
    // the URL's `?session=` (`useActiveSessionId`,
    // NotificationsProvider.tsx:106), which the route's chat binds
    // (use-session.ts:5256-5258), and `ChatSurface` marks its own strip's
    // tabs read (ChatSurface.tsx:1132-1136, :2366-2389), whatever the
    // store's workspace is. Off the chat route no session is on screen
    // (U21p6i16), as in the TS since U21p6i17: its hook keeps a bound id
    // only while the page it was bound on is shown (useActiveSessionId.ts:
    // 78-85), and no other page's URL binds one.
    let chat = state.chat_workspace().map(|w| w.id.clone());
    let strip = chat.as_deref().and_then(|ws| state.strip(ws));
    let session = state
        .on_chat()
        .then(|| strip.and_then(|s| s.shown()).map(str::to_owned))
        .flatten();
    let tabs: Vec<String> = strip.map(|s| s.tabs().to_vec()).unwrap_or_default();
    let names: BTreeMap<String, String> = state
        .workspaces()
        .iter()
        .map(|w| (w.id.clone(), w.display_name()))
        .collect();
    // `useAttentionRef`: visible and focused (GF141).
    let attending = shell.window_active && !shell.window_hidden;
    let split = shell
        .split_chat_tab()
        .filter(|_| attending && shell.focused_pane() == crate::split_view::SplitPaneId::Split);
    let beside: Vec<(String, String)> = chat
        .clone()
        .zip(split)
        .into_iter()
        .chain(
            shell
                .detached_chats
                .values()
                .filter_map(|e| e.view.read(cx).attended()),
        )
        .collect();
    let host = Host {
        beside: beside.clone(),
        active_workspace: workspace.clone(),
        active_session: session.clone(),
        attending,
        names,
        theme: shell.theme,
        permission: NotifyState::Granted,
    };
    let seen = Seen {
        workspace,
        chat,
        session,
        beside,
        tabs,
        attending,
    };
    let prev = std::mem::replace(&mut shell.notifications.seen, seen.clone());
    let regained = attending && !prev.attending;
    let counted = regained
        && shell.notifications.seen_at.take().is_some_and(|at| {
            cx.background_executor().now().duration_since(at) < crate::shell::RETURN_PAIR
        });
    center.update(cx, |c, cx| {
        c.set_host(host, cx);
        // The provider's visibility recovery: the counts again, in case
        // the stream silently dropped.
        if regained && !counted && shell_had_frame(&prev) {
            c.refresh_counts(cx);
        }
        // ChatSurface's effect on `session.sessionId`, and the attention
        // regain.
        if let Some(sid) = &seen.session
            && (prev.session != seen.session || prev.workspace != seen.workspace || regained)
        {
            c.mark_session_read(sid, cx);
        }
        for (ws, sid) in seen.beside.iter().filter(|b| !prev.beside.contains(b)) {
            c.mark_session_read_in(ws, sid, cx);
        }
        // A closed tab ("I'm done with this session"), from the strip on
        // screen.
        if prev.chat == seen.chat {
            for id in prev.tabs.iter().filter(|t| !seen.tabs.contains(t)) {
                c.mark_session_read(id, cx);
            }
        }
    });
    if let Some(rail) = shell.rail_view() {
        let view = center.clone().into();
        let total_unread: usize = center
            .read(cx)
            .unread()
            .counts()
            .into_iter()
            .map(|(_, n)| n as usize)
            .sum();
        rail.update(cx, |r, cx| {
            r.set_notifications(Some(view), cx);
            r.set_unread_notifications(total_unread, cx);
        });
    }
    // A workspace in the state map the list doesn't have (made elsewhere):
    // the list again, once per set of strangers (rows outlive their
    // workspace, so it may never show up).
    let known: Vec<String> = shell
        .state()
        .workspaces()
        .iter()
        .map(|w| w.id.clone())
        .collect();
    let mut stale: Vec<String> = center
        .read(cx)
        .unread()
        .counts()
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| !known.contains(id))
        .collect();
    stale.sort();
    // Not before the list's first answer.
    if !stale.is_empty() && !known.is_empty() {
        let key = stale.join(",");
        if shell.notifications.refetched_for_stale != key {
            shell.notifications.refetched_for_stale = key;
            shell.reload_workspaces_then(None, cx);
        }
    }
}

/// Whether an earlier frame was seen (the first frame's "regain" is the
/// mount, whose counts fetch the center already made).
fn shell_had_frame(prev: &Seen) -> bool {
    *prev != Seen::default()
}

/// `counts[id] ?? 0`.
pub(crate) fn unread_count(shell: &Shell, workspace_id: &str, cx: &gpui_kit::App) -> u32 {
    shell
        .notifications
        .center
        .as_ref()
        .map_or(0, |c| c.read(cx).unread().count(workspace_id))
}

/// `unreadBySession` for the active workspace.
pub(crate) fn tab_unread(shell: &Shell, cx: &gpui_kit::App) -> BTreeMap<String, u32> {
    let Some(ws) = shell.state().active_workspace().map(|w| w.id.clone()) else {
        return BTreeMap::new();
    };
    shell
        .notifications
        .center
        .as_ref()
        .map(|c| c.read(cx).unread().per_session(&ws))
        .unwrap_or_default()
}

/// A workspace tile's badge (`workspace-notification-badge-<id>`): the
/// accent dot at the top right, `99+` past 99, ringed in the rail's
/// background.
pub(crate) fn tile_badge(
    shell: &Shell,
    workspace_id: &str,
    c: &crate::ui::Colors,
    cx: &gpui_kit::App,
) -> Option<AnyElement> {
    let n = unread_count(shell, workspace_id, cx);
    let selector = format!("workspace-notification-badge-{workspace_id}");
    (n > 0).then(|| corner_badge(n, selector, c.accent, c.background))
}

/// The narrow window's hamburger badge
/// (`sidenav-workspaces-toggle-badge`): the other workspaces' unread.
pub(crate) fn hamburger_badge(
    shell: &Shell,
    c: &crate::ui::Colors,
    cx: &gpui_kit::App,
) -> Option<AnyElement> {
    let center = shell.notifications.center.as_ref()?;
    let active = shell.state().active_workspace().map(|w| w.id.clone());
    let n = center.read(cx).unread().others_unread(active.as_deref());
    (n > 0).then(|| {
        corner_badge(
            n,
            "sidenav-workspaces-toggle-badge".into(),
            c.accent,
            c.panel,
        )
    })
}

/// `absolute -right-0.5 -top-0.5 h-3.5 min-w-3.5 rounded-full
/// bg-[var(--accent)] px-1 text-[9px] font-medium leading-none text-white
/// shadow ring-1`.
pub(crate) fn corner_badge(
    n: u32,
    selector: String,
    accent: gpui_kit::Hsla,
    ring: gpui_kit::Hsla,
) -> AnyElement {
    div()
        .debug_selector(move || selector.clone())
        .absolute()
        .right(px(-2.))
        .top(px(-2.))
        .flex()
        .items_center()
        .justify_center()
        .h(px(14.))
        .min_w(px(14.))
        .px(px(4.))
        .rounded_full()
        .bg(accent)
        .border_1()
        .border_color(ring)
        .shadow_sm()
        .text_size(px(9.))
        .line_height(px(9.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(gpui_kit::white())
        .child(badge_label(n))
        .into_any_element()
}

/// `SystemTile`'s `cornerChar`: `absolute -right-0.5 -top-0.5 h-3.5 w-3.5
/// rounded-full bg-[var(--accent)] text-[8.5px] font-semibold leading-none
/// text-white shadow ring-1`.
pub(crate) fn corner_char(
    text: String,
    accent: gpui_kit::Hsla,
    ring: gpui_kit::Hsla,
) -> AnyElement {
    div()
        .debug_selector(|| "systemtile-corner-char".into())
        .absolute()
        .right(px(-2.))
        .top(px(-2.))
        .flex()
        .items_center()
        .justify_center()
        .size(px(14.))
        .rounded_full()
        .bg(accent)
        .border_1()
        .border_color(ring)
        .shadow_sm()
        .text_size(px(8.5))
        .line_height(px(8.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(gpui_kit::white())
        .child(text)
        .into_any_element()
}

/// A tab's badge (`session-tab-unread`): `rounded-full px-1.5 py-px
/// text-[9px] font-semibold leading-none bg-[var(--accent)]/85
/// text-[var(--background)]`, titled "N unread notification(s)".
pub(crate) fn tab_badge(n: u32, idx: usize, c: &crate::ui::Colors) -> Option<AnyElement> {
    (n > 0).then(|| {
        let title = tab_badge_title(n);
        unread_pill(n, c)
            .id(gpui_kit::ElementId::Name(
                format!("tab-unread-{idx}").into(),
            ))
            .debug_selector(move || format!("tab-unread-{idx}"))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(window, cx)
            })
            .into_any_element()
    })
}

/// A hidden tab's badge in the overflow menu's row (U15a3,
/// SessionTabs.tsx:967-974): the tab badge's pill, `99+` past 99, with no
/// `title` (so no tooltip) and no test id. Its `aria-label` is the row's
/// description ([`overflow_row_description`]).
pub(crate) fn overflow_badge(n: u32, idx: usize, c: &crate::ui::Colors) -> Option<AnyElement> {
    (n > 0).then(|| {
        unread_pill(n, c)
            .debug_selector(move || format!("overflow-unread-{idx}"))
            .into_any_element()
    })
}

/// The dragged tab's clone's unread badge (U15a3b,
/// SessionTabs.tsx:1085-1094): the tab badge's pill, `99+` past 99, with no
/// tooltip (the clone is `aria-hidden` and `pointer-events: none`).
pub(crate) fn drag_clone_badge(n: u32, c: &crate::ui::Colors) -> Option<AnyElement> {
    (n > 0).then(|| {
        unread_pill(n, c)
            .debug_selector(|| "tab-drag-clone-unread".into())
            .into_any_element()
    })
}

/// What a hidden tab's row says after its name: the badge's `aria-label`
/// (`${n} unread notification${n === 1 ? "" : "s"}`, SessionTabs.tsx:969),
/// nothing while it has no badge.
pub fn overflow_row_description(unread: u32) -> Option<String> {
    (unread > 0).then(|| tab_badge_title(unread))
}

/// `shrink-0 rounded-full bg-[var(--accent)]/85 px-1.5 py-px text-[9px]
/// font-semibold leading-none text-[var(--background)]` around
/// `n > 99 ? "99+" : n` (SessionTabs.tsx:837-842, :970-972, :1085-1094).
fn unread_pill(n: u32, c: &crate::ui::Colors) -> gpui_kit::Div {
    div()
        .flex_none()
        .rounded_full()
        .px(px(6.))
        .py(px(1.))
        .bg(c.alpha(c.accent, 85.))
        .text_color(c.background)
        .text_size(px(9.))
        .line_height(px(9.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(badge_label(n))
}
