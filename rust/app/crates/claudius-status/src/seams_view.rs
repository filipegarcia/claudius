//! The status line's seams on screen (U09c): the workspace chip and its
//! switcher, the session picker, the agent picker's menu, the notification
//! menu, copy session ID, the focus toggle and the verbosity selector,
//! with the classes of `StatusLine.tsx`, `SessionPicker.tsx` and
//! `SessionNotifyMenu.tsx`.
//!
//! What the page around `StatusLine` holds comes in as a [`StatusHost`]
//! (the workspaces, the focus level, the notification permission, the
//! cached verbosity); what only the page can do goes out as a
//! [`StatusEvent`] (navigation, the tab strip's switch and new session,
//! focus, a `localStorage` write, the workspace list's refetch, an OS
//! notification). The seams' own requests (the agent list, the
//! notification prefs, the workspace PATCHes) go through the target's
//! `fetch`; the chat's actions (`setAgent`, `refreshSessions`) through its
//! `act`.

use std::time::Duration;

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_chat::verbose::Verbose;
use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_gpui_theme::picture::Picture;
use claudius_gpui_theme::{clipped_fill_bottom, fonts, hsla, inner_radius};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    Task, deferred, div, px,
};

use crate::notify::{self, Patch, Permission, Prefs};
use crate::seams::{self, AgentEntry, Focus, Mark, WorkspaceEntry};
use crate::target::get;
use crate::verbose;
use crate::view::{Colors, PickerAnchor, Popup, StatusLineView, a, icon, id, sel, step, tip};

/// What the page around the status line holds (ChatSurface's props).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusHost {
    /// The chat's workspace (`activeWorkspace`): the chip, the session
    /// picker's root, the verbosity's and the notifications' workspace.
    pub workspace: Option<WorkspaceEntry>,
    /// `useWorkspaces().items`, the switcher's rows.
    pub workspaces: Vec<WorkspaceEntry>,
    /// `useWorkspaces().activeId`.
    pub active_id: Option<String>,
    /// Uploaded workspace icons the host has read, by workspace id.
    pub icons: Vec<(String, Picture)>,
    pub focus: Focus,
    /// `onCycleFocus` is wired: the focus toggle shows.
    pub cycle_focus: bool,
    /// `notificationsState` (with `onToggleNotifications`): the bell shows.
    pub notifications: Option<Permission>,
    /// `localStorage["claudius.verbose.<workspace>"]`.
    pub verbose_cache: Option<String>,
    /// The tab the chat route shows (a fixture target follows it).
    pub tab: Option<String>,
    /// The rail's SessionCard is on screen: the model picker it hosts in
    /// the TS opens under its header (U09p), not under the model chip.
    pub card_shown: bool,
}

/// What the status line asks of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusEvent {
    /// A link or a workspace switch's page load (`select(id, "/workspace")`,
    /// "View all sessions").
    Navigate(String),
    /// The session picker's `onSwitchSession(id)`: the strip adds the tab
    /// and the chat switches to it.
    SwitchSession(String),
    /// "New session" (`session.createNewSession()`).
    NewSession,
    /// The focus toggle (`cycleFocus()`).
    CycleFocus,
    /// `refreshWorkspaces()` after the notifications PATCH.
    RefreshWorkspaces,
    /// A `localStorage` write (the verbosity cache).
    Store { key: String, value: String },
    /// "Send test notification" (`bridge.notifications.show`).
    TestNotification { title: String, body: String },
    /// The cost chip (`onOpenCost`, `setOverlay("cost")`, U28b).
    OpenCost,
    /// The context chip (`onOpenContext`, `setOverlay("context")`, GF276).
    OpenContext,
}

impl gpui_kit::EventEmitter<StatusEvent> for StatusLineView {}

/// The notification menu's state (`SessionNotifyMenu`).
#[derive(Default)]
pub(crate) struct NotifyState {
    pub(crate) prefs: Option<Prefs>,
    pub(crate) loading: bool,
    /// The menu's clock (0 until it first opens).
    pub(crate) now_ms: f64,
    pub(crate) sent: bool,
    /// The session the prefs were last fetched for while open.
    pub(crate) key: Option<String>,
    pub(crate) fetch: Option<Task<()>>,
    pub(crate) tick: Option<Task<()>>,
    pub(crate) tasks: Vec<Task<()>>,
}

/// The seams' state in the view.
#[derive(Default)]
pub(crate) struct Seams {
    pub(crate) host: StatusHost,
    /// `null` until the agent list first loaded (StatusLine.tsx:953).
    pub(crate) agents: Option<Vec<AgentEntry>>,
    pub(crate) agents_task: Option<Task<()>>,
    /// The last read of the list failed: the next opening asks again.
    pub(crate) agents_failed: bool,
    pub(crate) copied: bool,
    pub(crate) notify: NotifyState,
    /// The verbosity's workspace and level (`useVerbose`).
    pub(crate) verbose: (Option<String>, Verbose),
    /// The read of the workspace's level, while it runs.
    pub(crate) verbose_read: Option<Task<()>>,
    /// The last read got no level: the chat's next mount asks again (GF142).
    pub(crate) verbose_unread: bool,
    /// The popover a click outside just closed, so its trigger's own
    /// press leaves it closed (`ref.contains(target)` in the TS).
    pub(crate) downed_out: Option<Popup>,
    pub(crate) timers: Vec<Task<()>>,
}

fn request(method: &'static str, url: String, body: Option<String>) -> FetchRequest {
    FetchRequest {
        id: FetchId(0),
        method,
        url,
        headers: if body.is_some() {
            vec![("Content-Type", "application/json")]
        } else {
            Vec::new()
        },
        body,
    }
}

impl StatusLineView {
    /// The page's parts (each render of the host; a change re-renders).
    pub fn set_host(&mut self, host: StatusHost, cx: &mut Context<Self>) {
        if self.seams.host == host {
            return;
        }
        let tab_moved = self.seams.host.tab != host.tab;
        let ws_moved = self.seams.host.workspace.as_ref().map(|w| &w.id)
            != host.workspace.as_ref().map(|w| &w.id);
        let left = self.seams.host.tab.is_some() && host.tab.is_none();
        self.seams.host = host;
        // Another workspace's chat, or one left and come back to, mounts a
        // new picker, which reads its own list (GF147).
        if ws_moved || left {
            self.seams.agents = None;
            self.seams.agents_task = None;
        }
        if tab_moved {
            self.target.show(self.seams.host.tab.as_deref());
        }
        if ws_moved || self.seams.verbose.0.is_none() {
            self.sync_verbose(cx);
        } else if tab_moved {
            self.retry_verbose(cx);
        }
        self.refresh(cx);
    }

    pub fn host(&self) -> &StatusHost {
        &self.seams.host
    }

    /// The agent list (`None` until it loaded).
    pub fn agents(&self) -> Option<&[AgentEntry]> {
        self.seams.agents.as_deref()
    }

    /// Copy session ID shows "Copied".
    pub fn copied(&self) -> bool {
        self.seams.copied
    }

    /// The chat's verbosity level (`useVerbose().verbose`).
    pub fn verbose_level(&self) -> Verbose {
        self.seams.verbose.1
    }

    /// The notification menu as it draws now.
    pub fn notify_model(&self) -> notify::NotifyModel {
        let n = &self.seams.notify;
        let ws_on = self
            .seams
            .host
            .workspace
            .as_ref()
            .is_some_and(|w| notify::workspace_enabled(&w.defaults));
        let perm = self.seams.host.notifications.unwrap_or_default();
        if self.utc {
            notify::notify_model(
                n.prefs.as_ref(),
                perm,
                ws_on,
                n.loading,
                n.now_ms,
                &chrono::Utc,
            )
        } else {
            notify::notify_model(
                n.prefs.as_ref(),
                perm,
                ws_on,
                n.loading,
                n.now_ms,
                &chrono::Local,
            )
        }
    }

    /// "Send test notification" shows "Sent".
    pub fn test_sent(&self) -> bool {
        self.seams.notify.sent
    }

    fn session_id(&self) -> Option<String> {
        self.props.as_ref().and_then(|p| p.session_id.clone())
    }

    /// A popover's trigger pressed: toggles it, unless that press is the
    /// click outside that just closed it.
    pub(crate) fn trigger(&mut self, popup: Popup, cx: &mut Context<Self>) {
        if self.seams.downed_out.take() == Some(popup) {
            return;
        }
        // The model chip's own press: its picker hangs off the chip.
        self.toggle_at(popup, Some(PickerAnchor::Chip), cx);
    }

    pub(crate) fn down_out(&mut self, popup: Popup, cx: &mut Context<Self>) {
        if self.open == Some(popup) {
            self.seams.downed_out = Some(popup);
            self.close(cx);
        }
    }

    /// What opening a seam's popover does.
    pub(crate) fn opened(&mut self, popup: Popup, cx: &mut Context<Self>) {
        match popup {
            // `useEffect(() => { if (!open) return; onRefresh(); … })`.
            Popup::Session => self.refresh_sessions(),
            Popup::Agent => {
                if std::mem::take(&mut self.seams.agents_failed) {
                    self.seams.agents = None;
                }
                self.load_agents(cx);
            }
            Popup::Notify => {
                self.seams.notify.now_ms = self.clock_ms();
                self.sync_notify(cx);
                self.notify_tick(cx);
            }
            _ => {}
        }
    }

    /// A popover closed.
    pub(crate) fn closed(&mut self, popup: Popup) {
        // The picker unmounts: its probe is aborted (U09d).
        if popup == Popup::Model {
            self.drop_probe();
        }
        if popup == Popup::Notify {
            self.seams.notify.tick = None;
            self.seams.notify.key = None;
        }
    }

    // ---- the workspace chip

    /// A switcher row: the active one only closes; another loads that
    /// workspace's page (`select(w.id, "/workspace")`).
    pub fn pick_workspace(&mut self, ws: &str, cx: &mut Context<Self>) {
        self.open = None;
        let Some(w) = &self.seams.host.workspace else {
            return;
        };
        let rows = seams::workspace_rows(
            &self.seams.host.workspaces,
            self.seams.host.active_id.as_deref(),
            w,
        );
        if let Some(r) = rows.iter().find(|r| r.entry.id == ws)
            && !r.active
        {
            cx.emit(StatusEvent::Navigate(seams::workspace_switch_url(ws)));
        }
        cx.notify();
    }

    // ---- the session picker

    /// `session.refreshSessions()`.
    pub fn refresh_sessions(&mut self) {
        self.target.refresh_sessions();
    }

    /// The picker's rows (`pickerSessions`, the workspace's root).
    pub fn session_rows(&self) -> Vec<seams::SessionRow> {
        let root = self
            .seams
            .host
            .workspace
            .as_ref()
            .map(|w| w.root_path.clone());
        let mut out = Vec::new();
        self.target.read(&mut |s: &ChatState| {
            let list =
                seams::picker_sessions(&s.sessions, s.session_id.as_deref(), root.as_deref());
            out = seams::session_rows(&list, s.session_id.as_deref(), s.accounts_configured);
        });
        out
    }

    /// A session row: another session switches (`if (!active)
    /// onSwitch(id)`); the menu closes.
    pub fn pick_session(&mut self, sid: &str, cx: &mut Context<Self>) {
        let active = self.session_id().as_deref() == Some(sid);
        if !active {
            cx.emit(StatusEvent::SwitchSession(sid.to_owned()));
        }
        self.open = None;
        cx.notify();
    }

    /// "New session".
    pub fn new_session(&mut self, cx: &mut Context<Self>) {
        cx.emit(StatusEvent::NewSession);
        self.open = None;
        cx.notify();
    }

    /// "View all sessions".
    pub fn all_sessions(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.emit(StatusEvent::Navigate(seams::ALL_SESSIONS_URL.into()));
        cx.notify();
    }

    // ---- the agent picker

    /// The list, fetched the first time the menu opens with a session
    /// (and kept: the picker stays mounted across a session switch). A read
    /// that failed lists none until the menu opens again (the TS keeps the
    /// empty list).
    pub(crate) fn load_agents(&mut self, cx: &mut Context<Self>) {
        if self.seams.agents.is_some() || self.seams.agents_task.is_some() {
            return;
        }
        let Some(url) = seams::agents_url(self.session_id().as_deref()) else {
            return;
        };
        let rx = self.target.fetch(get(url));
        self.seams.agents_task = Some(cx.spawn(async move |this, cx| {
            let outcome = rx
                .await
                .unwrap_or_else(|_| FetchOutcome::Failed("Failed to fetch".into()));
            let _ = this.update(cx, |this, cx| {
                this.seams.agents_failed = !outcome.ok();
                this.seams.agents = Some(seams::agents_from(&outcome));
                this.seams.agents_task = None;
                cx.notify();
            });
        }));
    }

    /// A row: `onPick(name)` (`session.setAgent`), `None` resetting to the
    /// default agent; the menu closes.
    pub fn pick_agent(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.open = None;
        self.target
            .act(Box::new(move |s, env| s.set_agent(name.as_deref(), env)));
        cx.notify();
    }

    // ---- the notification menu

    /// The prefs, fetched when the menu opens (and again for a new
    /// session while it's open).
    pub(crate) fn sync_notify(&mut self, cx: &mut Context<Self>) {
        let key = (self.open == Some(Popup::Notify))
            .then(|| self.session_id())
            .flatten()
            .filter(|s| !s.is_empty());
        if key == self.seams.notify.key {
            return;
        }
        self.seams.notify.key = key.clone();
        let Some(sid) = key else {
            self.seams.notify.fetch = None;
            return;
        };
        self.fetch_prefs(&sid, cx);
    }

    fn fetch_prefs(&mut self, sid: &str, cx: &mut Context<Self>) {
        self.seams.notify.loading = true;
        let rx = self.target.fetch(get(notify::prefs_url(sid)));
        self.seams.notify.fetch = Some(cx.spawn(async move |this, cx| {
            let outcome = rx
                .await
                .unwrap_or_else(|_| FetchOutcome::Failed("Failed to fetch".into()));
            let _ = this.update(cx, |this, cx| {
                if let Some(p) = notify::prefs_from(&outcome) {
                    this.seams.notify.prefs = Some(p);
                }
                this.seams.notify.loading = false;
                cx.notify();
            });
        }));
    }

    /// The open menu's clock, every 30 s.
    fn notify_tick(&mut self, cx: &mut Context<Self>) {
        self.seams.notify.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(notify::NOW_TICK_MS))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    this.seams.notify.now_ms = this.clock_ms();
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// "Workspace notifications": `setEnabled(!enabled)` (a `PATCH` of the
    /// workspace's defaults), then the workspace list's refetch.
    pub fn toggle_workspace_notifications(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.seams.host.workspace.clone() else {
            return;
        };
        let next = !notify::workspace_enabled(&w.defaults);
        let (url, body) = notify::set_enabled_request(&w.id, &w.defaults, next);
        let rx = self.target.fetch(request("PATCH", url, Some(body)));
        self.seams
            .notify
            .tasks
            .push(cx.spawn(async move |this, cx| {
                if let Ok(FetchOutcome::Response { .. }) = rx.await {
                    let _ = this.update(cx, |_, cx| cx.emit(StatusEvent::RefreshWorkspaces));
                }
            }));
    }

    /// "Send test notification": the desktop's bridge always takes it.
    pub fn send_test_notification(&mut self, cx: &mut Context<Self>) {
        if self.seams.host.notifications == Some(Permission::Unsupported) {
            return;
        }
        cx.emit(StatusEvent::TestNotification {
            title: notify::TEST_TITLE.into(),
            body: notify::TEST_BODY.into(),
        });
        self.seams.notify.sent = true;
        cx.notify();
        self.seams.timers.push(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(notify::TEST_FEEDBACK_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.seams.notify.sent = false;
                cx.notify();
            });
        }));
    }

    /// A per-session action: the prefs change at once, then the POST's
    /// reply replaces them; a failed request (or a reply that isn't JSON)
    /// fetches them again.
    pub fn patch_notify(&mut self, patch: Patch, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id().filter(|s| !s.is_empty()) else {
            return;
        };
        let now = self.clock_ms();
        self.seams.notify.prefs = Some(patch.apply(self.seams.notify.prefs.as_ref(), &sid, now));
        cx.notify();
        let rx = self
            .target
            .fetch(request("POST", notify::prefs_url(&sid), Some(patch.body())));
        self.seams
            .notify
            .tasks
            .push(cx.spawn(async move |this, cx| {
                let outcome = rx
                    .await
                    .unwrap_or_else(|_| FetchOutcome::Failed("Failed to fetch".into()));
                let _ = this.update(cx, |this, cx| {
                    let refetch = match &outcome {
                        FetchOutcome::Failed(_) => true,
                        FetchOutcome::Response { .. } if outcome.ok() => {
                            match notify::prefs_from(&outcome) {
                                Some(p) => {
                                    this.seams.notify.prefs = Some(p);
                                    false
                                }
                                None => true,
                            }
                        }
                        FetchOutcome::Response { .. } => false,
                    };
                    if refetch {
                        this.fetch_prefs(&sid, cx);
                    }
                    cx.notify();
                });
            }));
    }

    // ---- copy session ID

    /// Writes the session id to the clipboard; "Copied" for 1.5 s.
    pub fn copy_session_id(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id().filter(|s| !s.is_empty()) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(sid));
        self.seams.copied = true;
        cx.notify();
        self.seams.timers.push(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(seams::COPIED_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.seams.copied = false;
                cx.notify();
            });
        }));
    }

    // ---- the verbosity selector

    /// A new workspace: the cached level (else the default), then the
    /// server's.
    fn sync_verbose(&mut self, cx: &mut Context<Self>) {
        let ws = self.seams.host.workspace.as_ref().map(|w| w.id.clone());
        let level =
            verbose::read_cache(self.seams.host.verbose_cache.as_deref()).unwrap_or_default();
        self.seams.verbose = (ws, level);
        self.seams.verbose_read = None;
        self.seams.verbose_unread = false;
        self.read_verbose(cx);
    }

    /// Asks again when the last read got no level: refused before the chat
    /// was there, or failed.
    pub(crate) fn retry_verbose(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.seams.verbose_unread) {
            self.read_verbose(cx);
        }
    }

    fn read_verbose(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.seams.verbose.0.clone() else {
            return;
        };
        let rx = self.target.fetch(get(verbose::workspace_url(&ws)));
        self.seams.verbose_read = Some(cx.spawn(async move |this, cx| {
            let outcome = rx.await.ok();
            let _ = this.update(cx, |this, cx| {
                let Some(level) = outcome.as_ref().and_then(verbose::server_level) else {
                    this.seams.verbose_unread = true;
                    return;
                };
                this.seams.verbose.1 = level;
                cx.emit(StatusEvent::Store {
                    key: verbose::cache_key(&ws),
                    value: level.id().into(),
                });
                cx.notify();
            });
        }));
    }

    /// A level from the menu: shown at once and cached, then saved to the
    /// workspace (its defaults read first). The same level only closes.
    pub fn pick_verbose(&mut self, level: Verbose, cx: &mut Context<Self>) {
        self.open = None;
        cx.notify();
        if level == self.seams.verbose.1 {
            return;
        }
        self.seams.verbose.1 = level;
        // A read on its way may answer the level before this pick.
        self.seams.verbose_read = None;
        self.seams.verbose_unread = false;
        let Some(ws) = self.seams.verbose.0.clone() else {
            return;
        };
        cx.emit(StatusEvent::Store {
            key: verbose::cache_key(&ws),
            value: level.id().into(),
        });
        let url = verbose::workspace_url(&ws);
        let target = self.target.clone();
        let read = target.fetch(get(url.clone()));
        // Detached: the save goes on when another workspace shows.
        cx.spawn(async move |_, _| {
            let Ok(read) = read.await else { return };
            if let Some(body) = verbose::patch_body(&read, level) {
                let _ = target.fetch(request("PATCH", url, Some(body))).await;
            }
        })
        .detach();
    }
}

// ------------------------------------------------------------------ drawing

fn hex(color: &str) -> Option<Hsla> {
    claudius_theme::color::parse(color).map(hsla)
}

/// `WorkspaceIcon` at `size` px.
fn mark(w: &WorkspaceEntry, host: &StatusHost, size: f32, c: &Colors) -> AnyElement {
    let radius = (size * 0.22).round();
    if let Mark::Image { .. } = &w.mark
        && let Some((_, image)) = host.icons.iter().find(|(id, _)| *id == w.id)
    {
        use gpui_kit::StyledImage as _;
        return div()
            .flex_none()
            .size(px(size))
            .child(
                image
                    .img()
                    .size(px(size))
                    .rounded(px(radius))
                    .object_fit(gpui_kit::ObjectFit::Cover)
                    .with_fallback({
                        let (mark, accent) = (w.mark.clone(), hsla(c.accent));
                        move || drawn_mark(&mark, size, accent)
                    }),
            )
            .into_any_element();
    }
    drawn_mark(&w.mark, size, hsla(c.accent))
}

/// The mark without an uploaded picture: its wand or its letter.
fn drawn_mark(mark: &Mark, size: f32, accent: Hsla) -> AnyElement {
    let radius = (size * 0.22).round();
    let white = step("white");
    let base = |bg: Hsla| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded(px(radius))
            .bg(bg)
            .text_color(white)
    };
    match mark {
        Mark::Wand { color } => base(color.as_deref().and_then(hex).unwrap_or(accent))
            .children(icon("WandSparkles", (size * 0.55).round(), white))
            .into_any_element(),
        Mark::Letter { letter, color } => base(hex(color).unwrap_or(accent))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px((size * 0.5).round()))
            .child(letter.clone())
            .into_any_element(),
        Mark::Image { letter } => base(accent)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px((size * 0.5).round()))
            .child(letter.clone())
            .into_any_element(),
    }
}

/// A popover's frame under its trigger (`absolute top-full mt-1 z-30
/// rounded-md border bg-[var(--panel)] shadow-2xl`).
fn menu_frame(name: &'static str, width: f32, right: bool, c: &Colors) -> gpui_kit::Stateful<Div> {
    div()
        .id(name)
        .debug_selector(move || name.into())
        .occlude()
        .absolute()
        .when(right, |d| d.right_0())
        .when(!right, |d| d.left_0())
        .top_full()
        .mt(px(4.))
        .w(px(width))
        .rounded(px(6.))
        .border_1()
        .border_color(hsla(c.border))
        .bg(hsla(c.panel))
        .shadow_2xl()
        .overflow_hidden()
}

/// A popover's uppercase heading (`px-3 py-1.5 text-[10px] uppercase
/// tracking-wide`), with a bottom rule.
fn menu_header(text: &str, c: &Colors) -> Div {
    div()
        .border_b_1()
        .border_color(hsla(c.border))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(10.))
        .line_height(px(14.))
        .text_color(hsla(c.muted))
        .child(text.to_uppercase())
}

/// A menu row (`flex w-full items-start gap-2 px-3 py-2 text-[11px]
/// hover:bg-[var(--panel-2)]`), highlighted when active.
fn menu_row(name: String, active: bool, c: &Colors) -> gpui_kit::Stateful<Div> {
    let panel_2 = hsla(c.panel_2);
    div()
        .id(id(name.clone()))
        .debug_selector(sel(name))
        .flex()
        .items_start()
        .gap(px(8.))
        .w_full()
        .px(px(12.))
        .py(px(8.))
        .text_size(px(11.))
        .line_height(px(15.))
        .cursor_pointer()
        .when(active, |d| d.bg(panel_2))
        .hover(move |d| d.bg(panel_2))
}

fn check(on: bool, c: &Colors) -> Div {
    div().mt(px(2.)).flex_none().children(icon(
        "Check",
        12.,
        if on {
            hsla(c.accent)
        } else {
            Hsla::transparent_black()
        },
    ))
}

fn wrap_menu(trigger: impl IntoElement, menu: Option<AnyElement>) -> AnyElement {
    div()
        .relative()
        .flex_none()
        .child(trigger)
        .children(menu.map(|m| deferred(m).with_priority(1)))
        .into_any_element()
}

fn closes_on_down_out(
    d: gpui_kit::Stateful<Div>,
    popup: Popup,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    d.on_mouse_down_out(cx.listener(move |this, _, _, cx| this.down_out(popup, cx)))
        // One that scrolls shows what Tab focuses in it (GF613).
        .a11y()
        .keyboard_scroll(c.accent)
        .into_any_element()
}

/// The workspace chip and its switcher (StatusLine.tsx:740).
pub(crate) fn workspace_chip(
    this: &StatusLineView,
    w: &WorkspaceEntry,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let open = this.open == Some(Popup::Workspace);
    let panel_2 = hsla(c.panel_2);
    // `flex min-w-0 max-w-[10rem] … sm:max-w-[14rem]` (StatusLine.tsx:768):
    // the name truncates as the row narrows.
    let trigger = div()
        .id("status-line-workspace")
        .debug_selector(|| "status-line-workspace".into())
        .flex()
        .min_w_0()
        .max_w(px(crate::line::label_max_w(this.viewport)))
        .items_center()
        .gap(px(6.))
        .rounded(px(6.))
        .px(px(4.))
        .py(px(2.))
        .cursor_pointer()
        .when(open, |d| d.bg(panel_2))
        .hover(move |d| d.bg(panel_2))
        .child(mark(w, &this.seams.host, 16., c))
        .child(
            div()
                .debug_selector(|| "status-line-workspace-name".into())
                .truncate()
                .text_color(hsla(c.foreground))
                .child(w.name.clone()),
        )
        .tooltip(tip(seams::workspace_title(w)))
        .pressable(Role::Button, format!("Workspace: {}", w.name), c.accent)
        .disclosure(open)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.trigger(Popup::Workspace, cx)),
        )
        .on_click(cx.listener(|this, e: &gpui_kit::ClickEvent, _, cx| {
            if e.is_keyboard() {
                this.trigger(Popup::Workspace, cx);
            }
        }))
        .a11y();
    let menu = open.then(|| {
        let rows = seams::workspace_rows(
            &this.seams.host.workspaces,
            this.seams.host.active_id.as_deref(),
            w,
        );
        let menu_inner = inner_radius(px(6.), px(1.));
        let panel_2 = hsla(c.panel_2);
        let last_idx = rows.len().saturating_sub(1);
        let items = rows.into_iter().enumerate().map(|(i, r)| {
            let wid = r.entry.id.clone();
            menu_row(format!("status-line-workspace-option-{wid}"), false, c)
                .relative()
                .when(i == last_idx, |d| d.rounded_b(menu_inner))
                .when(r.active, |d| {
                    d.child(clipped_fill_bottom(panel_2, menu_inner))
                })
                .items_center()
                .child(check(r.active, c).mt(px(0.)))
                .child(mark(&r.entry, &this.seams.host, 16., c))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(c.foreground))
                        .child(r.entry.name.clone()),
                )
                .pressable(Role::MenuItem, r.entry.name.clone(), c.accent)
                .aria_selected(r.active)
                .on_click(cx.listener(move |this, _, _, cx| this.pick_workspace(&wid, cx)))
                .a11y()
        });
        closes_on_down_out(
            menu_frame("status-line-workspace-menu", 256., false, c)
                .max_h(px(320.))
                .overflow_y_scroll()
                .child(menu_header(seams::WORKSPACE_MENU_HEADER, c))
                .children(items),
            Popup::Workspace,
            c,
            cx,
        )
    });
    // `relative flex min-w-0` (:755): the chip's root shrinks with the
    // row, and its button with it (no `flex_none` wrapper between them),
    // down to its icon: past the point where the name has truncated away,
    // the TS's chip keeps shrinking and its icon spills over the `·` after
    // it; here the icon stays whole.
    let shrinks = crate::line::RowItem::Workspace.shrinks();
    div()
        .relative()
        .flex()
        .map(|d| {
            if shrinks {
                d.min_w(px(crate::line::WORKSPACE_CHIP_MIN_PX))
            } else {
                d.flex_none()
            }
        })
        .child(trigger)
        .children(menu.map(|m| deferred(m).with_priority(1)))
        .into_any_element()
}

/// The session picker (SessionPicker.tsx:63).
pub(crate) fn session_picker(
    this: &StatusLineView,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let open = this.open == Some(Popup::Session);
    let current = this.session_id();
    let (border, panel_2) = (hsla(c.border), hsla(c.panel_2));
    let trigger = div()
        .id("session-picker-button")
        .debug_selector(|| "session-picker-button".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(if open {
            border
        } else {
            Hsla::transparent_black()
        })
        .when(open, |d| d.bg(panel_2))
        .hover(move |d| d.border_color(border).bg(panel_2))
        .px(px(6.))
        .py(px(2.))
        .cursor_pointer()
        .child(
            div()
                .debug_selector(|| "session-picker-label".into())
                .whitespace_nowrap()
                .font_family(fonts::MONO)
                .child(seams::session_label(current.as_deref())),
        )
        .children(icon("ChevronDown", 12., a(c.muted, 60.)))
        .tooltip(tip(seams::session_title(current.as_deref())))
        .pressable(
            Role::Button,
            format!("Session: {}", seams::session_label(current.as_deref())),
            c.accent,
        )
        .disclosure(open)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.trigger(Popup::Session, cx)),
        )
        .on_click(cx.listener(|this, e: &gpui_kit::ClickEvent, _, cx| {
            if e.is_keyboard() {
                this.trigger(Popup::Session, cx);
            }
        }))
        .a11y();
    let menu = open.then(|| {
        let rows = this.session_rows();
        let n = rows.len();
        let items = rows.into_iter().map(|r| {
            let sid = r.id.clone();
            let item_label = r.title.clone().unwrap_or_else(|| "Untitled".into());
            menu_row(format!("session-picker-option-{sid}"), r.active, c)
                .text_size(px(12.))
                .line_height(px(16.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(match &r.title {
                            Some(t) => div()
                                .truncate()
                                .text_color(hsla(c.foreground))
                                .child(t.clone()),
                            None => div().italic().text_color(hsla(c.muted)).child("Untitled"),
                        })
                        .child(
                            div()
                                .truncate()
                                .text_color(hsla(c.muted))
                                .child(r.meta.clone()),
                        ),
                )
                .when(r.active, |d| {
                    d.child(
                        div()
                            .mt(px(2.))
                            .text_size(px(10.))
                            .text_color(hsla(c.accent))
                            .child("\u{25cf}"),
                    )
                })
                .pressable(Role::MenuItem, item_label, c.accent)
                .aria_selected(r.active)
                .on_click(cx.listener(move |this, _, _, cx| this.pick_session(&sid, cx)))
                .a11y()
        });
        let foot = |name: &'static str, glyph: &str, label: &'static str, muted: bool| {
            let fg = hsla(c.foreground);
            div()
                .id(name)
                .debug_selector(move || name.into())
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .px(px(12.))
                .py(px(8.))
                .text_size(px(12.))
                .cursor_pointer()
                .when(muted, |d| d.text_color(hsla(c.muted)))
                .hover(move |d| d.bg(panel_2).text_color(fg))
                .children(icon(
                    glyph,
                    14.,
                    if muted {
                        hsla(c.muted)
                    } else {
                        hsla(c.foreground)
                    },
                ))
                .child(label)
        };
        closes_on_down_out(
            menu_frame("session-picker-menu", 320., false, c)
                .rounded(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .border_b_1()
                        .border_color(border)
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(10.))
                        .text_color(hsla(c.muted))
                        .child(seams::sessions_header(n).to_uppercase())
                        .child(
                            div()
                                .id("session-picker-refresh")
                                .debug_selector(|| "session-picker-refresh".into())
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(20.))
                                .rounded(px(4.))
                                .cursor_pointer()
                                .hover(move |d| d.bg(panel_2))
                                .pressable(Role::Button, "Refresh", c.accent)
                                .children(icon("RefreshCw", 12., hsla(c.muted)))
                                .tooltip(tip("Refresh".into()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_sessions();
                                    cx.notify();
                                }))
                                .a11y(),
                        ),
                )
                .child(
                    div()
                        .id("session-picker-list")
                        .max_h(px(288.))
                        .overflow_y_scroll()
                        .when(n == 0, |d| {
                            d.child(
                                div()
                                    .px(px(12.))
                                    .py(px(12.))
                                    .text_size(px(12.))
                                    .text_color(hsla(c.muted))
                                    .child("No sessions yet."),
                            )
                        })
                        .children(items)
                        .a11y()
                        .keyboard_scroll(c.accent),
                )
                .child(
                    div()
                        .border_t_1()
                        .border_color(border)
                        .child(
                            foot("session-picker-new", "Plus", "New session", false)
                                .pressable(Role::MenuItem, "New session", c.accent)
                                .on_click(cx.listener(|this, _, _, cx| this.new_session(cx)))
                                .a11y(),
                        )
                        .child(
                            foot(
                                "session-picker-all",
                                "ArrowRight",
                                "View all sessions",
                                true,
                            )
                            .border_t_1()
                            .border_color(border)
                            .rounded_b(inner_radius(px(8.), px(1.)))
                            .tooltip(tip("Browse the full session history".into()))
                            .pressable(Role::MenuItem, "View all sessions", c.accent)
                            .on_click(cx.listener(|this, _, _, cx| this.all_sessions(cx)))
                            .a11y(),
                        ),
                ),
            Popup::Session,
            c,
            cx,
        )
    });
    wrap_menu(trigger, menu)
}

/// The agent picker's menu under the agent pill (StatusLine.tsx:1016).
pub(crate) fn agent_menu(
    this: &StatusLineView,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let current = this.props.as_ref().and_then(|p| p.main_agent.clone());
    let row = |name: String, checked: bool, title: String, notes: Vec<(String, bool)>| {
        menu_row(name, checked, c).child(check(checked, c)).child(
            div()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(c.foreground))
                        .child(title),
                )
                .children(notes.into_iter().map(|(t, mono)| {
                    div()
                        .truncate()
                        .text_size(px(10.))
                        .text_color(hsla(c.muted))
                        .when(mono, |d| d.font_family(fonts::MONO).opacity(0.7))
                        .child(t)
                })),
        )
    };
    let default_checked = seams::agent_checked(current.as_deref(), None);
    let default = row(
        "agent-picker-default".into(),
        default_checked,
        seams::AGENT_DEFAULT_LABEL.into(),
        vec![(seams::AGENT_DEFAULT_NOTE.into(), false)],
    )
    .pressable(Role::MenuItem, seams::AGENT_DEFAULT_LABEL, c.accent)
    .aria_selected(default_checked)
    .on_click(cx.listener(|this, _, _, cx| this.pick_agent(None, cx)))
    .a11y();
    let note = |name: &'static str, text: &'static str| {
        div()
            .debug_selector(move || name.into())
            .px(px(12.))
            .py(px(8.))
            .text_size(px(10.))
            .text_color(hsla(c.muted))
            .child(text)
    };
    let mut frame = menu_frame("agent-picker-menu", 256., false, c)
        .child(menu_header(seams::AGENT_MENU_HEADER, c))
        .child(default);
    match &this.seams.agents {
        None => frame = frame.child(note("agent-picker-loading", seams::AGENTS_LOADING)),
        Some(list) => {
            let last_idx = list.len().saturating_sub(1);
            let menu_inner = inner_radius(px(6.), px(1.));
            for (i, a) in list.iter().enumerate() {
                let name = a.name.clone();
                let checked = seams::agent_checked(current.as_deref(), Some(&a.name));
                let mut notes = Vec::new();
                notes.extend(a.description.clone().map(|d| (d, false)));
                notes.extend(a.model.clone().map(|m| (m, true)));
                frame = frame.child(
                    row(
                        format!("agent-picker-option-{}", a.name),
                        checked,
                        a.name.clone(),
                        notes,
                    )
                    .when(i == last_idx, |d| d.rounded_b(menu_inner))
                    .pressable(Role::MenuItem, a.name.clone(), c.accent)
                    .aria_selected(checked)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.pick_agent(Some(name.clone()), cx)),
                    )
                    .a11y(),
                );
            }
            if list.is_empty() {
                frame = frame.child(note("agent-picker-empty", seams::AGENTS_NONE));
            }
        }
    }
    closes_on_down_out(frame, Popup::Agent, c, cx)
}

/// The agent pill, now the agent picker's trigger, with its menu.
pub(crate) fn agent_picker(
    this: &StatusLineView,
    pill: gpui_kit::Stateful<Div>,
    label: &str,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let open = this.open == Some(Popup::Agent);
    let panel = hsla(c.panel);
    let trigger = pill
        .cursor_pointer()
        .when(open, |d| d.opacity(1.).bg(panel))
        .hover(move |d| d.opacity(1.).bg(panel))
        .pressable(Role::Button, format!("Agent: {label}"), c.accent)
        .disclosure(open)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.trigger(Popup::Agent, cx)),
        )
        .on_click(cx.listener(|this, e: &gpui_kit::ClickEvent, _, cx| {
            if e.is_keyboard() {
                this.trigger(Popup::Agent, cx);
            }
        }))
        .a11y();
    let menu = open.then(|| agent_menu(this, c, cx));
    wrap_menu(trigger, menu)
}

/// A right-cluster button (`rounded-md border border-[var(--border)]
/// bg-[var(--panel-2)] px-1.5 py-0.5 hover:bg-[var(--panel)]`).
fn cluster_button(name: &'static str, c: &Colors) -> gpui_kit::Stateful<Div> {
    let panel = hsla(c.panel);
    cluster_base(name, c).hover(move |d| d.bg(panel))
}

fn cluster_base(name: &'static str, c: &Colors) -> gpui_kit::Stateful<Div> {
    div()
        .id(name)
        .debug_selector(move || name.into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(hsla(c.border))
        .bg(hsla(c.panel_2))
        .px(px(6.))
        .py(px(2.))
        .cursor_pointer()
}

/// The bell and the notification menu (SessionNotifyMenu.tsx:213).
pub(crate) fn notify_menu(
    this: &StatusLineView,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let m = this.notify_model();
    let open = this.open == Some(Popup::Notify);
    let bell = if m.bell_on {
        "session-notify-bell-on"
    } else {
        "session-notify-bell-off"
    };
    let trigger = cluster_button("session-notify-trigger", c)
        .child(div().debug_selector(sel(bell)).children(if m.bell_on {
            icon("Bell", 12., step("emerald-400"))
        } else {
            icon("BellOff", 12., hsla(c.muted))
        }))
        .tooltip(tip(m.trigger_title.clone()))
        .pressable(Role::Button, "Notifications", c.accent)
        .disclosure(open)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.trigger(Popup::Notify, cx)),
        )
        .on_click(cx.listener(|this, e: &gpui_kit::ClickEvent, _, cx| {
            if e.is_keyboard() {
                this.trigger(Popup::Notify, cx);
            }
        }))
        .a11y();
    let menu = open.then(|| notify_panel(this, &m, c, cx));
    wrap_menu(trigger, menu)
}

fn notify_panel(
    this: &StatusLineView,
    m: &notify::NotifyModel,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let panel_2 = hsla(c.panel_2);
    let ws_on = this
        .seams
        .host
        .workspace
        .as_ref()
        .is_some_and(|w| notify::workspace_enabled(&w.defaults));
    let item = |name: &'static str, enabled: bool| {
        div()
            .id(name)
            .debug_selector(move || name.into())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .w_full()
            .px(px(12.))
            .py(px(6.))
            .when(enabled, |d| {
                d.cursor_pointer().hover(move |d| d.bg(panel_2))
            })
            .when(!enabled, |d| d.opacity(0.4))
    };
    let small = |text: String, color: Hsla| div().text_size(px(10.)).text_color(color).child(text);
    let label = |text: &'static str| div().text_color(hsla(c.foreground)).child(text);
    let section = |text: &'static str| {
        div()
            .px(px(12.))
            .py(px(4.))
            .text_size(px(10.))
            .text_color(hsla(c.muted))
            .child(text.to_uppercase())
    };
    let mut panel = div()
        .id("session-notify-menu")
        .debug_selector(|| "session-notify-menu".into())
        .occlude()
        .absolute()
        .right_0()
        .top_full()
        .mt(px(6.))
        .w(px(256.))
        .rounded(px(6.))
        .border_1()
        .border_color(hsla(c.border))
        .bg(hsla(c.panel))
        .py(px(4.))
        .text_size(px(12.))
        .line_height(px(16.))
        .shadow_lg()
        .child(
            div()
                .px(px(12.))
                .py(px(8.))
                .text_size(px(10.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(c.muted))
                .child("NOTIFICATIONS"),
        )
        .child(
            item("session-notify-workspace", true)
                .pressable(Role::Switch, "Workspace notifications", c.accent)
                .toggle(ws_on)
                .child(label("Workspace notifications"))
                .child(small(
                    if ws_on { "On" } else { "Off" }.into(),
                    if ws_on {
                        step("emerald-400")
                    } else {
                        hsla(c.muted)
                    },
                ))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_workspace_notifications(cx)))
                .a11y(),
        )
        .child(
            item("session-notify-test", m.supported)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(hsla(c.foreground))
                        .children(icon("Send", 12., hsla(c.foreground)))
                        .child("Send test notification"),
                )
                .when(this.test_sent(), |d| {
                    d.child(small("Sent".into(), step("emerald-400")))
                })
                // `disabled={!supported}` (SessionNotifyMenu.tsx:258).
                .clickable_or_disabled(
                    !m.supported,
                    Role::MenuItem,
                    "Send test notification",
                    c.accent,
                    cx.listener(|this, _, _, cx| this.send_test_notification(cx)),
                ),
        );
    if m.denied {
        panel = panel.child(
            div()
                .mx(px(12.))
                .my(px(4.))
                .rounded(px(4.))
                .border_1()
                .border_color(hsla(c.border))
                .bg(panel_2)
                .px(px(8.))
                .py(px(4.))
                .text_size(px(10.))
                .text_color(hsla(c.muted))
                .child(notify::DENIED_NOTICE),
        );
    }
    if this.session_id().is_some_and(|s| !s.is_empty()) {
        let blocked = m.blocked;
        panel = panel
            .child(div().my(px(4.)).h(px(1.)).bg(hsla(c.border)))
            .child(section("This session"))
            .child(
                item("session-notify-block", true)
                    .pressable(Role::Switch, "Block this session", c.accent)
                    .toggle(blocked)
                    .child(label("Block this session"))
                    .child(small(
                        if blocked { "Blocked" } else { "Off" }.into(),
                        if blocked {
                            step("rose-400")
                        } else {
                            hsla(c.muted)
                        },
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.patch_notify(Patch::toggle_block(blocked), cx)
                    }))
                    .a11y(),
            )
            .child(section("Snooze"));
        for (i, (text, minutes, checked)) in m.snoozes.iter().cloned().enumerate() {
            let names = [
                "session-notify-snooze-15",
                "session-notify-snooze-60",
                "session-notify-snooze-120",
                "session-notify-snooze-720",
            ];
            let enabled = !m.snooze_disabled;
            panel = panel.child(
                item(names[i], enabled)
                    .child(div().child(text))
                    .when(checked, |d| {
                        d.children(icon("Check", 12., step("emerald-400")))
                    })
                    .aria_selected(checked)
                    // `disabled={blocked || loading}` (SessionNotifyMenu.tsx:304).
                    .clickable_or_disabled(
                        !enabled,
                        Role::MenuItem,
                        text,
                        c.accent,
                        cx.listener(move |this, _, _, cx| {
                            this.patch_notify(Patch::snooze(minutes), cx)
                        }),
                    ),
            );
        }
        if let Some(clear) = m.clear_label.clone() {
            let fg = hsla(c.foreground);
            panel = panel.child(
                div()
                    .id("session-notify-clear")
                    .debug_selector(|| "session-notify-clear".into())
                    .w_full()
                    .px(px(12.))
                    .py(px(6.))
                    .text_size(px(10.))
                    .text_color(hsla(c.muted))
                    .cursor_pointer()
                    .hover(move |d| d.bg(panel_2).text_color(fg))
                    .pressable(Role::MenuItem, clear.clone(), c.accent)
                    .child(clear)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.patch_notify(Patch::clear_snooze(), cx)),
                    )
                    .a11y(),
            );
        }
    } else {
        panel = panel.child(
            div()
                .px(px(12.))
                .py(px(8.))
                .text_size(px(10.))
                .text_color(hsla(c.muted))
                .child(notify::NO_SESSION_NOTE),
        );
    }
    closes_on_down_out(panel, Popup::Notify, c, cx)
}

/// Copy session ID (StatusLine.tsx:1089): none without a session.
pub(crate) fn copy_button(
    this: &StatusLineView,
    wide: bool,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> Option<AnyElement> {
    let sid = this.session_id().filter(|s| !s.is_empty())?;
    let copied = this.copied();
    Some(
        cluster_button("status-line-copy", c)
            .children(if copied {
                icon("Check", 12., step("emerald-400"))
            } else {
                icon("Copy", 12., hsla(c.muted))
            })
            .when(wide, |d| {
                d.child(
                    div()
                        .debug_selector(|| "status-line-copy-label".into())
                        .text_size(px(10.))
                        .child(seams::copy_label(copied)),
                )
            })
            .tooltip(tip(seams::copy_title(&sid)))
            .pressable(Role::Button, seams::copy_label(copied), c.accent)
            .on_click(cx.listener(|this, _, _, cx| this.copy_session_id(cx)))
            .a11y()
            .into_any_element(),
    )
}

/// The focus toggle (StatusLine.tsx:632).
pub(crate) fn focus_toggle(
    this: &StatusLineView,
    wide: bool,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let level = this.seams.host.focus;
    let pressed = level.pressed();
    let accent = hsla(c.accent);
    let name = format!("focus-toggle-{}", level.as_str());
    let panel = hsla(c.panel);
    cluster_base("focus-toggle", c)
        .when(pressed, |d| {
            d.border_color(Hsla { a: 0.5, ..accent })
                .bg(Hsla { a: 0.15, ..accent })
                .text_color(accent)
        })
        .when(!pressed, |d| d.hover(move |d| d.bg(panel)))
        .child(div().debug_selector(sel(name)).children(icon(
            "Focus",
            12.,
            if pressed { accent } else { hsla(c.muted) },
        )))
        .when(level == Focus::Zen || wide, |d| {
            d.child(
                div()
                    .debug_selector(|| "focus-toggle-label".into())
                    .text_size(px(10.))
                    .child(level.label()),
            )
        })
        .tooltip(tip(level.title().into()))
        .pressable(Role::Button, level.label(), c.accent)
        .toggle(pressed)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(StatusEvent::CycleFocus)))
        .a11y()
        .into_any_element()
}

/// The verbosity selector (StatusLine.tsx:866).
pub(crate) fn verbose_selector(
    this: &StatusLineView,
    wide: bool,
    c: &Colors,
    cx: &mut Context<StatusLineView>,
) -> AnyElement {
    let level = this.verbose_level();
    let open = this.open == Some(Popup::Verbose);
    let trigger = cluster_button("verbose-selector", c)
        .when(open, |d| d.bg(hsla(c.panel)))
        .child(
            div()
                .debug_selector(sel(format!("verbose-selector-{}", level.id())))
                .children(icon("Eye", 12., hsla(c.muted))),
        )
        .when(wide, |d| {
            d.child(
                div()
                    .debug_selector(|| "verbose-selector-label".into())
                    .text_size(px(10.))
                    .child(level.label()),
            )
        })
        .tooltip(tip(verbose::trigger_title(level)))
        .pressable(
            Role::Button,
            format!("Verbosity: {}", level.label()),
            c.accent,
        )
        .disclosure(open)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.trigger(Popup::Verbose, cx)),
        )
        .on_click(cx.listener(|this, e: &gpui_kit::ClickEvent, _, cx| {
            if e.is_keyboard() {
                this.trigger(Popup::Verbose, cx);
            }
        }))
        .a11y();
    let menu = open.then(|| {
        let rows = Verbose::ALL.into_iter().map(|lvl| {
            let active = lvl == level;
            menu_row(format!("verbose-option-{}", lvl.id()), active, c)
                .child(check(active, c))
                .child(
                    div()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(c.foreground))
                                .child(lvl.label()),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .line_height(px(14.))
                                .text_color(hsla(c.muted))
                                .child(verbose::description(lvl)),
                        ),
                )
                .pressable(Role::MenuItem, lvl.label(), c.accent)
                .aria_selected(active)
                .on_click(cx.listener(move |this, _, _, cx| this.pick_verbose(lvl, cx)))
                .a11y()
        });
        closes_on_down_out(
            menu_frame("verbose-selector-menu", 256., true, c)
                .child(menu_header(verbose::MENU_HEADER, c))
                .children(rows)
                .child(
                    div()
                        .border_t_1()
                        .border_color(hsla(c.border))
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(px(9.5))
                        .line_height(px(13.))
                        .text_color(hsla(c.muted))
                        .child(verbose::MENU_NOTE),
                ),
            Popup::Verbose,
            c,
            cx,
        )
    });
    wrap_menu(trigger, menu)
}
