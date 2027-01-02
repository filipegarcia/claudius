//! [`NotificationCenter`]: the provider in the app (its state, the live
//! stream, the read actions) and the drawer it draws (the rail's
//! `NotificationsDrawer`: the trigger with its badge, and the popover with
//! the list).
//!
//! The shell makes one per window, tells it what the page knows
//! ([`Host`]: the active workspace and session, whether the window is
//! attended, the workspaces' names), reads the badges off it
//! ([`NotificationCenter::unread`]) and carries out its jumps
//! ([`CenterEvent::Jump`]).
//!
//! On creation it does what the provider does on mount: the counts fetch,
//! the stream (reopened after an error with the 1 s → 15 s backoff, the
//! counts fetched again each time), and the drawer's list fetch, then a
//! refetch on every state tick (an older fetch's answer is dropped, as the
//! effect's abort drops it).
//!
//! Accessibility (U22h): every control is a `pressable` Button, reached by
//! Tab and pressed by Enter or Space: the trigger (named "Notifications",
//! its `title` the description, `expanded` with the drawer), "Mark all
//! read", "Turn on", each row (NotificationsDrawer.tsx:246-256's
//! `role="button" tabIndex={0}` with Enter / Space; named by its primary
//! text, the second line its description; its focus shows `panel-2`, the
//! TS's `focus-visible:bg-[var(--panel-2)]`), the peek's expander (named
//! by its `title`, `aria-expanded`, :275-288) and "Mark read" (:308-317).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role, held_row, scroll};
use claudius_gpui_theme::clamp::clamped_text;
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color};
use futures::StreamExt as _;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, Div, ElementId, EventEmitter, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Task, Window, deferred, div, px,
};

use crate::center::{self, Body, Center, RowModel};
use crate::data::{NotificationsData, StreamMsg};
use crate::os::{DeliverGate, NotifyState, OsNotifier};
use crate::state::{
    self, Jump, Recent, StreamEvent, Unread, jump_of, same_session_visible, session_read_needed,
    stream_event,
};
use crate::types::{NotificationRow, is_actionable_kind};

/// The reconnect backoff's first step and its cap.
pub const BACKOFF_START: Duration = Duration::from_millis(1000);
pub const BACKOFF_MAX: Duration = Duration::from_millis(15000);

/// What the page knows that the center reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Host {
    /// `useWorkspaces().activeId`.
    pub active_workspace: Option<String>,
    /// `useActiveSessionId()`: the session on screen.
    pub active_session: Option<String>,
    /// Sessions the user also looks at, outside the page's own chat, each
    /// with its workspace. Read as they arrive, like the active one's.
    pub beside: Vec<(String, String)>,
    /// `useAttentionRef`: the window is shown and focused.
    pub attending: bool,
    /// Each workspace's name (the rows' workspace label).
    pub names: BTreeMap<String, String>,
    pub theme: ThemeName,
    /// The permission banner's state (`granted` natively: none shows).
    pub permission: NotifyState,
}

impl Default for Host {
    fn default() -> Self {
        Host {
            active_workspace: None,
            active_session: None,
            beside: Vec::new(),
            attending: false,
            names: BTreeMap::new(),
            theme: ThemeName::Dark,
            permission: NotifyState::Granted,
        }
    }
}

/// What the center asks the shell for.
#[derive(Clone, Debug, PartialEq)]
pub enum CenterEvent {
    /// `jumpTo(row)`'s navigation.
    Jump(Jump),
    /// The permission banner's "Turn on".
    RequestPermission,
}

impl EventEmitter<CenterEvent> for NotificationCenter {}

pub struct NotificationCenter {
    data: Arc<dyn NotificationsData>,
    os: Arc<dyn OsNotifier>,
    unread: Unread,
    recent: Recent,
    center: Center,
    host: Host,
    fixed_now: Option<f64>,
    /// The drawer's refetch key (`stateVersion`) its last fetch ran for.
    listed_version: f64,
    list_generation: u64,
    list_task: Option<Task<()>>,
    /// A press outside the open drawer closed it in this event (cleared
    /// once the event is done).
    closed_by_press: bool,
    /// The trigger's press was that press: its click leaves the drawer
    /// closed (`triggerRef.current?.contains(t)` in the TS).
    swallow_click: bool,
    focus: FocusHandle,
    _stream: Option<Task<()>>,
    tasks: Vec<Task<()>>,
    counts_task: Option<Task<()>>,
}

fn epoch_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_millis() as f64)
}

impl NotificationCenter {
    /// Over `data`, delivering OS notifications to `os`; mounted (see the
    /// module docs).
    pub fn new(
        data: Arc<dyn NotificationsData>,
        os: Arc<dyn OsNotifier>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut c = NotificationCenter {
            data,
            os,
            unread: Unread::default(),
            recent: Recent::default(),
            center: Center::default(),
            host: Host::default(),
            fixed_now: None,
            listed_version: 0.,
            list_generation: 0,
            list_task: None,
            closed_by_press: false,
            swallow_click: false,
            focus: cx.focus_handle(),
            _stream: None,
            tasks: Vec::new(),
            counts_task: None,
        };
        c.refresh_counts(cx);
        c.fetch_list(cx);
        c._stream = Some(c.open_stream(cx));
        c
    }

    /// The provider's live stream, reopened after each error.
    fn open_stream(&self, cx: &mut Context<Self>) -> Task<()> {
        let data = self.data.clone();
        cx.spawn(async move |this, cx| {
            let mut backoff = BACKOFF_START;
            loop {
                let mut s = data.stream();
                while let Some(msg) = s.next().await {
                    match msg {
                        StreamMsg::Open => backoff = BACKOFF_START,
                        StreamMsg::Message(d) => {
                            if this.update(cx, |t, cx| t.on_message(&d, cx)).is_err() {
                                return;
                            }
                        }
                        StreamMsg::Error => break,
                    }
                }
                drop(s);
                if this.update(cx, |t, cx| t.refresh_counts(cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(backoff).await;
                backoff = (backoff * 2).min(BACKOFF_MAX);
            }
        })
    }

    /// A fixed clock (the tests and the screenshots).
    pub fn set_now(&mut self, now: Option<f64>) {
        self.fixed_now = now;
    }

    fn now(&self) -> f64 {
        self.fixed_now.unwrap_or_else(epoch_ms)
    }

    // ---- what the shell reads -------------------------------------------

    /// The state map every badge reads.
    pub fn unread(&self) -> &Unread {
        &self.unread
    }

    pub fn recent(&self) -> &Recent {
        &self.recent
    }

    /// The drawer's state.
    pub fn drawer(&self) -> &Center {
        &self.center
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    /// The drawer's rows as drawn now.
    pub fn rows(&self) -> Vec<RowModel> {
        self.center.rows(
            self.now(),
            self.host.active_workspace.as_deref(),
            &self.host.names,
        )
    }

    // ---- what the shell tells it ----------------------------------------

    /// The page's state (redraws when it changed).
    pub fn set_host(&mut self, host: Host, cx: &mut Context<Self>) {
        if self.host != host {
            self.host = host;
            cx.notify();
        }
    }

    // ---- the provider ----------------------------------------------------

    /// `refreshCounts()`: the counts fetch, its states version-gated.
    pub fn refresh_counts(&mut self, cx: &mut Context<Self>) {
        let fut = self.data.counts();
        // One at a time: the answer of the last one asked for counts.
        self.counts_task = Some(cx.spawn(async move |this, cx| {
            let Some(body) = fut.await else { return };
            let _ = this.update(cx, |t, cx| {
                if t.unread.apply_counts(&body) {
                    t.state_changed(cx);
                }
            });
        }));
    }

    fn state_changed(&mut self, cx: &mut Context<Self>) {
        let v = self.unread.state_version();
        // `useEffect(…, [stateVersion])`: NaN never equals itself.
        if v != self.listed_version {
            self.listed_version = v;
            self.fetch_list(cx);
        }
        cx.notify();
    }

    /// The drawer's fetch; an earlier one still running is dropped.
    fn fetch_list(&mut self, cx: &mut Context<Self>) {
        self.list_generation += 1;
        let generation = self.list_generation;
        let fut = self.data.list();
        self.list_task = Some(cx.spawn(async move |this, cx| {
            let result = fut.await;
            let _ = this.update(cx, |t, cx| {
                if t.list_generation == generation {
                    t.center.listed(result);
                    cx.notify();
                }
            });
        }));
    }

    /// One stream message (`es.onmessage`).
    pub fn on_message(&mut self, data: &str, cx: &mut Context<Self>) {
        match stream_event(data) {
            Some(StreamEvent::State(s)) => {
                if self.unread.apply(&s) {
                    self.state_changed(cx);
                }
            }
            Some(StreamEvent::Notification(row)) => self.arrived(*row, cx),
            None => {}
        }
    }

    fn arrived(&mut self, row: NotificationRow, cx: &mut Context<Self>) {
        let h = &self.host;
        let session = row.session_id.as_deref();
        let beside = h.beside.iter().any(|(ws, sid)| {
            same_session_visible(&row, Some(ws.as_str()), Some(sid.as_str()), true)
        });
        let auto = beside
            || same_session_visible(
                &row,
                h.active_workspace.as_deref(),
                h.active_session.as_deref(),
                h.attending,
            );
        let gate = DeliverGate {
            attending: h.attending,
            is_same_session: session.is_some() && session == h.active_session.as_deref(),
            is_actionable_kind: is_actionable_kind(&row.kind),
        };
        let now = self.now();
        self.recent.push(row.clone(), auto.then_some(now));
        if auto {
            self.fire(self.data.mark_read(&row.id, &row.workspace_id), cx);
        } else {
            self.os.notify(&row, gate);
        }
        cx.notify();
    }

    fn fire(&mut self, fut: futures::future::BoxFuture<'static, ()>, cx: &mut Context<Self>) {
        self.tasks.retain(|t| !t.is_ready());
        self.tasks.push(cx.spawn(async move |_, _| fut.await));
    }

    /// `markRead(id, workspaceId)`: the buffer's flip, then the POST.
    pub fn mark_read(
        &mut self,
        id: &str,
        workspace_id: &str,
        cx: &mut Context<Self>,
    ) -> futures::future::BoxFuture<'static, ()> {
        let now = self.now();
        self.recent.mark_read(id, now);
        cx.notify();
        self.data.mark_read(id, workspace_id)
    }

    /// `markAllRead(workspaceId)`: the buffer's flip, then the POST (the
    /// tile menu's "Clear N notifications").
    pub fn mark_all_read(
        &mut self,
        workspace_id: &str,
        cx: &mut Context<Self>,
    ) -> futures::future::BoxFuture<'static, ()> {
        let now = self.now();
        self.recent.mark_all(workspace_id, now);
        cx.notify();
        self.data.mark_all_read(workspace_id)
    }

    /// The tile menu's "Clear N notifications".
    pub fn clear_workspace(&mut self, workspace_id: &str, cx: &mut Context<Self>) {
        let fut = self.mark_all_read(workspace_id, cx);
        self.fire(fut, cx);
    }

    /// `markSessionRead(sessionId)` for the active workspace: nothing when
    /// neither the map nor the buffer holds something it would clear.
    pub fn mark_session_read(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if let Some(ws) = self.host.active_workspace.clone() {
            self.mark_session_read_in(&ws, session_id, cx);
        }
    }

    /// [`Self::mark_session_read`] for a session of `ws`.
    pub fn mark_session_read_in(&mut self, ws: &str, session_id: &str, cx: &mut Context<Self>) {
        if !session_read_needed(&self.unread, &self.recent, ws, session_id) {
            return;
        }
        let now = self.now();
        self.recent.mark_session(ws, session_id, now);
        let fut = self.data.mark_session_read(ws, session_id);
        self.fire(fut, cx);
        cx.notify();
    }

    /// `jumpTo(row)`: read it if it isn't, then the navigation.
    pub fn jump(&mut self, row: &NotificationRow, cx: &mut Context<Self>) {
        if row.unread() {
            let fut = self.mark_read(&row.id, &row.workspace_id, cx);
            self.fire(fut, cx);
        }
        cx.emit(CenterEvent::Jump(jump_of(
            row,
            self.host.active_workspace.as_deref(),
        )));
    }

    /// "Send test notification": through the OS seam.
    pub fn send_test(&self, title: &str, body: &str) -> bool {
        self.os.test(title, body)
    }

    // ---- the drawer ------------------------------------------------------

    /// The trigger.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.center.toggle() {
            self.fetch_list(cx);
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// A press outside the open drawer: it closes, and a trigger pressed
    /// in the same event keeps it closed.
    fn pressed_outside(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.center.open {
            self.closed_by_press = true;
            cx.defer_in(window, |this, _, _| this.closed_by_press = false);
            self.close(cx);
        }
    }

    /// A click outside, or Escape.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.center.open {
            self.center.close();
            cx.notify();
        }
    }

    /// The center's `markRead(id)`: nothing for a row the list doesn't
    /// hold; the row leaves the list once the POST answered.
    pub fn mark_row_read(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(ws) = self.center.workspace_of(id) else {
            return;
        };
        let fut = self.mark_read(id, &ws, cx);
        let id = id.to_owned();
        self.tasks.push(cx.spawn(async move |this, cx| {
            fut.await;
            let _ = this.update(cx, |t, cx| {
                t.center.removed(&id);
                cx.notify();
            });
        }));
    }

    /// "Mark all read": every workspace with unread, then the list empties.
    pub fn mark_all(&mut self, cx: &mut Context<Self>) {
        let futs: Vec<_> = self
            .unread
            .with_unread()
            .iter()
            .map(|ws| self.mark_all_read(ws, cx))
            .collect();
        self.tasks.push(cx.spawn(async move |this, cx| {
            futures::future::join_all(futs).await;
            let _ = this.update(cx, |t, cx| {
                t.center.cleared();
                cx.notify();
            });
        }));
    }

    /// A row's click: close, read it, jump (the read and the jump run
    /// side by side).
    pub fn open_row(&mut self, id: &str, cx: &mut Context<Self>) {
        self.center.close();
        let row = self.center.items.iter().find(|r| r.id == id).cloned();
        self.mark_row_read(id, cx);
        if let Some(row) = row {
            self.jump(&row, cx);
        }
        cx.notify();
    }

    pub fn toggle_expanded(&mut self, id: &str, cx: &mut Context<Self>) {
        self.center.toggle_expanded(id);
        cx.notify();
    }
}

// ---- drawing ------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Colors {
    foreground: Rgba,
    panel: Rgba,
    panel_2: Rgba,
    border: Rgba,
    muted: Rgba,
    accent: Rgba,
}

impl Colors {
    fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        }
    }
}

fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

/// `text-[Npx]` with the inherited 1.5 line height.
fn text(d: Div, size: f32) -> Div {
    d.text_size(px(size)).line_height(px(size * 1.5))
}

fn sel(s: String) -> impl Fn() -> String + 'static {
    move || s.clone()
}

impl Render for NotificationCenter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::of(self.host.theme);
        let unread = self.unread.total_unread();
        let trigger = div()
            .id("notifications-drawer-trigger")
            .debug_selector(|| "notifications-drawer-trigger".into())
            // NotificationsDrawer.tsx:96-115: a button whose text names it,
            // its `title` ("3 unread notifications") the description.
            .pressable(Role::Button, center::TITLE, c.accent)
            .aria_description(center::title_attr(unread))
            .disclosure(self.center.open)
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.swallow_click = std::mem::take(&mut this.closed_by_press);
                }),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                if !std::mem::take(&mut this.swallow_click) {
                    this.toggle(window, cx);
                }
            }))
            .flex()
            .w_full()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            .px(px(8.))
            .py(px(6.))
            .cursor_pointer()
            .hover(|d| d.bg(h(c.panel_2)))
            .text_color(if unread > 0 {
                h(c.foreground)
            } else {
                h(c.muted)
            })
            .child(icon("Bell", 12., h(c.accent)))
            .child(
                text(div(), 11.)
                    .font_weight(FontWeight::MEDIUM)
                    .child(center::TITLE),
            )
            .when(unread > 0, |d| {
                d.child(
                    div()
                        .debug_selector(|| "notifications-drawer-badge".into())
                        .ml_auto()
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(14.))
                        .min_w(px(14.))
                        .px(px(4.))
                        .rounded_full()
                        .bg(h(c.accent))
                        .text_size(px(9.))
                        .line_height(px(9.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(gpui_kit::white())
                        .child(state::badge_label(unread)),
                )
            });
        let tooltip_text = center::title_attr(unread);
        let trigger = trigger
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip_text.clone()).build(window, cx)
            })
            .a11y();
        div()
            .relative()
            .mb(px(12.))
            .child(trigger)
            .when(self.center.open, |d| {
                // The list follows Tab's focus (U22k2a); its scroll lasts
                // as long as the drawer is open.
                let scroll = scroll::area_handle("notifications-list-scroll", window, cx);
                d.child(self.panel(&c, unread, &scroll, cx))
            })
    }
}

impl NotificationCenter {
    fn panel(
        &self,
        c: &Colors,
        unread: u32,
        scroll: &gpui_kit::ScrollHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .child(
                text(div(), 11.)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(h(c.muted))
                    .child(center::TITLE.to_uppercase()),
            )
            .when(unread > 0, |d| {
                d.child(
                    text(div(), 10.)
                        .id("notifications-mark-all")
                        .debug_selector(|| "notifications-mark-all".into())
                        .pressable(Role::Button, center::MARK_ALL, c.accent)
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .cursor_pointer()
                        .text_color(h(c.muted))
                        .hover(|d| d.text_color(h(c.foreground)))
                        .child(icon("CheckCheck", 12., h(c.muted)))
                        .child(center::MARK_ALL)
                        .on_click(cx.listener(|this, _, _, cx| this.mark_all(cx)))
                        .a11y(),
                )
            });
        let banner = match self.host.permission {
            NotifyState::Default => Some(
                text(div(), 11.)
                    .debug_selector(|| "notifications-permission-off".into())
                    .mx(px(8.))
                    .mb(px(4.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(a(c.accent, 40.))
                    .bg(a(c.accent, 10.))
                    .px(px(8.))
                    .py(px(8.))
                    .text_color(h(c.foreground))
                    .flex()
                    .gap(px(4.))
                    .child(center::PERMISSION_OFF)
                    .child(
                        div()
                            .id("notifications-turn-on")
                            .debug_selector(|| "notifications-turn-on".into())
                            .pressable(Role::Button, center::TURN_ON, c.accent)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(h(c.accent))
                            .cursor_pointer()
                            .child(center::TURN_ON)
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(CenterEvent::RequestPermission)),
                            )
                            .a11y(),
                    )
                    .into_any_element(),
            ),
            NotifyState::Denied => Some(
                text(div(), 10.)
                    .debug_selector(|| "notifications-permission-blocked".into())
                    .mx(px(8.))
                    .mb(px(4.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .px(px(8.))
                    .py(px(8.))
                    .text_color(h(c.muted))
                    .child(center::PERMISSION_BLOCKED)
                    .into_any_element(),
            ),
            _ => None,
        };
        let placeholder = |label: &'static str, selector: &'static str| {
            div()
                .debug_selector(move || selector.into())
                .px(px(12.))
                .py(px(24.))
                .text_center()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(h(c.muted))
                .child(label)
                .into_any_element()
        };
        let list: AnyElement = match self.center.body() {
            Body::Loading => placeholder(center::LOADING, "notifications-loading"),
            Body::Empty => placeholder(center::CAUGHT_UP, "notifications-empty"),
            Body::List => {
                let rows = self.rows();
                let last = rows.len().saturating_sub(1);
                div()
                    .children(
                        rows.into_iter()
                            .enumerate()
                            // A new one comes in above them (GF633).
                            .map(|(i, r)| held_row(r.id.clone(), row(r, i == last, c, cx))),
                    )
                    .into_any_element()
            }
        };
        deferred(
            div()
                .id("notifications-drawer-panel")
                .debug_selector(|| "notifications-drawer-panel".into())
                .track_focus(&self.focus)
                .occlude()
                .absolute()
                .right_0()
                .top_full()
                .mt(px(4.))
                .w(px(320.))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel))
                .py(px(4.))
                .shadow_lg()
                .child(header)
                .children(banner)
                .child(
                    div()
                        .id("notifications-list")
                        .max_h(px(384.))
                        .overflow_y_scroll()
                        .scroll_focus_into_view(scroll)
                        .child(list),
                )
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                    if e.keystroke.key == "escape" {
                        this.close(cx);
                    }
                }))
                .on_mouse_down_out(
                    cx.listener(|this, _, window, cx| this.pressed_outside(window, cx)),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

/// `NotificationRowItem`.
fn row(r: RowModel, last: bool, c: &Colors, cx: &mut Context<NotificationCenter>) -> AnyElement {
    let id = r.id.clone();
    let primary = text(div(), 12.)
        .debug_selector(sel(format!("notification-primary-{}", r.id)))
        .min_w_0()
        .flex_1()
        .line_height(px(16.))
        .when(!r.expanded, |d| d.truncate())
        .when(r.expanded, |d| d.whitespace_normal())
        .when(r.unread, |d| {
            d.font_weight(FontWeight::MEDIUM)
                .text_color(h(c.foreground))
        })
        .when(!r.unread, |d| d.text_color(h(c.muted)))
        .child(r.primary.clone());
    let expand = r.expandable.then(|| {
        let id = id.clone();
        div()
            .id(ElementId::Name(
                format!("notification-peek-expand-{}", r.id).into(),
            ))
            .debug_selector(sel(format!("notification-peek-expand-{}", r.id)))
            // Named by its `title`; `aria-expanded`.
            .pressable(Role::Button, expand_title(r.expanded), c.accent)
            .disclosure(r.expanded)
            .flex_none()
            .text_size(px(9.))
            .line_height(px(13.5))
            .text_color(a(c.muted, 70.))
            .hover(|d| d.text_color(h(c.foreground)))
            .cursor_pointer()
            .child(if r.expanded { "\u{25be}" } else { "\u{25b8}" })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_expanded(&id, cx);
            }))
            .a11y()
    });
    let dot = r.unread.then(|| {
        div()
            .ml_auto()
            .flex_none()
            .size(px(6.))
            .rounded_full()
            .bg(h(c.accent))
    });
    let second = r.secondary.clone().map(|s| {
        text(div(), 10.)
            // `line-clamp-2` (NotificationsDrawer.tsx:294/296): "…" ends
            // the second line when there is more (Chromium's last line).
            .text_color(h(c.muted))
            .child(clamped_text(s, 2))
    });
    let label = r.workspace_label.clone().map(|l| {
        div()
            .rounded(px(4.))
            .bg(h(c.panel_2))
            .px(px(4.))
            .py(px(1.))
            .font_family(fonts::MONO)
            .text_size(px(9.))
            .line_height(px(13.5))
            .text_color(h(c.muted))
            .child(l)
    });
    let mark = r.unread.then(|| {
        let id = id.clone();
        div()
            .id(ElementId::Name(
                format!("notification-mark-read-{}", r.id).into(),
            ))
            .debug_selector(sel(format!("notification-mark-read-{}", r.id)))
            .pressable(Role::Button, center::MARK_READ, c.accent)
            .cursor_pointer()
            .hover(|d| d.text_color(h(c.foreground)))
            .child(center::MARK_READ)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.mark_row_read(&id, cx);
            }))
            .a11y()
    });
    let meta = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(9.))
        .line_height(px(13.5))
        .text_color(a(c.muted, 70.))
        .children(label)
        .child(
            div()
                .debug_selector(sel(format!("notification-clock-{}", r.id)))
                .child(r.clock.clone()),
        )
        .children(mark);
    div()
        .border_color(h(c.border))
        .when(!last, |d| d.border_b_1())
        .when(r.unread, |d| d.bg(a(c.panel_2, 40.)))
        .child(
            div()
                .id(ElementId::Name(format!("notification-row-{}", r.id).into()))
                .debug_selector(sel(format!("notification-row-{}", r.id)))
                // `role="button" tabIndex={0}`, Enter / Space (GPUI's
                // keyboard click), `focus-visible:bg-[var(--panel-2)]`.
                .pressable(Role::Button, r.primary.clone(), c.accent)
                .focus_visible({
                    let bg = h(c.panel_2);
                    move |s| s.bg(bg)
                })
                .when_some(r.secondary.clone(), |d, s| d.aria_description(s))
                .on_click(cx.listener(move |this, _, _, cx| this.open_row(&id, cx)))
                .flex()
                .w_full()
                .items_start()
                .gap(px(8.))
                .px(px(12.))
                .py(px(8.))
                .cursor_pointer()
                .hover(|d| d.bg(h(c.panel_2)))
                .child(
                    div()
                        .mt(px(2.))
                        .flex_none()
                        .child(icon(r.icon, 14., h(c.muted))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .flex_1()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(primary)
                                .children(expand)
                                .children(dot),
                        )
                        .children(second)
                        .child(meta),
                )
                .a11y(),
        )
        .into_any_element()
}

/// The peek expander's `title` (NotificationsDrawer.tsx:279).
pub fn expand_title(expanded: bool) -> &'static str {
    if expanded {
        "Show less"
    } else {
        "Show full message"
    }
}
