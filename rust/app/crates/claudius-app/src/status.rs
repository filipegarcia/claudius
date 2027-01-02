//! The chat route's status line over a live chat (U09a): a
//! [`StatusTarget`] over the [`LiveChat`] the shell has mounted, as
//! `ChatSurface` hands `useSession()`'s state and actions to `StatusLine`.
//!
//! The shell sets the mounted chat ([`LiveStatus::set_chat`]) and forwards
//! each new snapshot ([`LiveStatus::changed`]); the status line reads the
//! chat's latest published state, runs the pickers' actions on it, and its
//! own requests (the model list, the settings, the context poll) go over
//! the chat's transport. With no chat mounted it reads nothing and its
//! actions and requests go nowhere.
//!
//! The seams (U09c): [`host`] is what the page around `StatusLine` holds
//! (the workspaces, focus, the notification permission, the cached
//! verbosity, the shown tab), set on the view each render;
//! [`Shell::on_status_event`] runs what the status line asks of the page.
//! Over the fixture (U09e) the status line reads a [`FixtureShellStatus`]:
//! the shown tab's session from the fixture's rows (and its transcript's
//! replayed state, T07b2c), its requests answered with demo replies.

use std::sync::{Arc, Mutex};

use claudius_chat::TranscriptSource;
use claudius_chat::verbose::Verbose;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use claudius_status::modes;
use claudius_status::notify::Permission;
use claudius_status::seams::{Focus, Mark, WorkspaceEntry};
use claudius_status::target::closed;
use claudius_status::verbose;
use claudius_status::{Act, FixtureStatus, StatusEvent, StatusHost, StatusLineView, StatusTarget};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::channel::oneshot;
use futures::stream::BoxStream;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Focusable as _, WeakEntity, Window,
};
use serde_json::{Value, json};

use crate::chat::{LiveChat, PickNotice};
use crate::data::{Workspace, WorkspaceIcon};
use crate::fixture::FixtureShellData;
use crate::nav::FocusLevel;
use crate::pane::PaneId;
use crate::shell::Shell;

#[derive(Default)]
struct Inner {
    chat: Option<LiveChat>,
    subscribers: Vec<UnboundedSender<()>>,
    /// Who hears of a pick that wasn't made.
    unsent: Option<PickNotice>,
    /// The resting tab's state as the page reads it, until either part of it
    /// is another one: each draw reads it several times (GP05).
    resting: Option<Resting>,
}

/// A restored tab's picture with the page's list of sessions.
struct Resting {
    picture: Arc<ChatState>,
    page: Arc<ChatState>,
    merged: Arc<ChatState>,
}

thread_local! {
    static RESTING_MERGES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How often this thread copied a resting tab's state (tests).
#[doc(hidden)]
pub fn resting_merges() -> u64 {
    RESTING_MERGES.with(std::cell::Cell::get)
}

/// `picture` with `page`'s list of sessions, which it has none of.
fn merged(
    kept: &mut Option<Resting>,
    picture: &Arc<ChatState>,
    page: &Arc<ChatState>,
) -> Arc<ChatState> {
    if let Some(r) = kept.as_ref()
        && Arc::ptr_eq(&r.picture, picture)
        && Arc::ptr_eq(&r.page, page)
    {
        return r.merged.clone();
    }
    RESTING_MERGES.with(|n| n.set(n.get() + 1));
    let mut s = ChatState::clone(picture);
    s.sessions = page.sessions.clone();
    let merged = Arc::new(s);
    *kept = Some(Resting {
        picture: picture.clone(),
        page: page.clone(),
        merged: merged.clone(),
    });
    merged
}

/// What the page says of a model, mode or other pick made in a tab that was
/// left before it woke, or didn't (GF386).
pub const PICK_NOT_SENT: &str =
    "Your last change wasn't made: the session hadn't opened yet. Please try again.";

/// The mounted live chat, for the status line.
#[derive(Clone, Default)]
pub struct LiveStatus {
    inner: Arc<Mutex<Inner>>,
}

impl LiveStatus {
    pub fn new() -> Self {
        Self::default()
    }

    /// The chat the route mounted, or `None` once it unmounts; setting the
    /// same chat is a no-op.
    pub fn set_chat(&self, chat: Option<LiveChat>) {
        {
            let mut inner = self.inner.lock().unwrap();
            let same = match (&inner.chat, &chat) {
                (Some(a), Some(b)) => a.ptr_eq(b),
                (None, None) => true,
                _ => false,
            };
            if same {
                return;
            }
            inner.chat = chat;
            inner.resting = None;
        }
        self.changed();
    }

    /// The chat published a new snapshot.
    pub fn changed(&self) {
        self.inner
            .lock()
            .unwrap()
            .subscribers
            .retain(|tx| tx.unbounded_send(()).is_ok());
    }

    fn chat(&self) -> Option<LiveChat> {
        self.inner.lock().unwrap().chat.clone()
    }

    /// Tells `notice` of the picks that aren't made, as they fail.
    pub(crate) fn report_to(&self, notice: PickNotice) {
        self.inner.lock().unwrap().unsent = Some(notice);
    }
}

impl StatusTarget for LiveStatus {
    fn read(&self, f: &mut dyn FnMut(&ChatState)) -> bool {
        let Some(chat) = self.chat() else {
            return false;
        };
        let snap = chat.snapshot();
        let Some(state) = snap.shown_state() else {
            // Still booting: the machine's own, as before it binds. A
            // restored tab's picture is on its way.
            if snap.shown_session().is_none() {
                f(&snap.state);
                return true;
            }
            return false;
        };
        if snap.resting.is_some() && !snap.state.sessions.is_empty() {
            let s = merged(&mut self.inner.lock().unwrap().resting, &state, &snap.state);
            f(&s);
        } else {
            self.inner.lock().unwrap().resting = None;
            f(&state);
        }
        true
    }

    fn act(&self, f: Act) {
        let Some(chat) = self.chat() else { return };
        match chat.shown_session() {
            // The shown tab's: a restored one wakes for it, once.
            Some(id) => {
                let unsent = self.inner.lock().unwrap().unsent.clone();
                chat.tell_or(&id, move |s, env| f(s, env), unsent)
            }
            None => {
                // No session yet, as while it opens: nothing would be made
                // of it, so the page says so (GF386).
                let unsent = self.inner.lock().unwrap().unsent.clone();
                if let Some(n) = unsent.filter(|_| chat.state().resting_id.is_none()) {
                    return n.send();
                }
                chat.act(move |s, env| f(s, env))
            }
        };
    }

    fn refresh_sessions(&self) {
        if let Some(chat) = self.chat() {
            chat.refresh_sessions();
        }
    }

    fn waking(&self) -> bool {
        self.chat().is_some_and(|c| c.snapshot().is_waking())
    }

    fn changes(&self) -> BoxStream<'static, ()> {
        let (tx, rx) = unbounded();
        self.inner.lock().unwrap().subscribers.push(tx);
        rx.boxed()
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        let asleep = |c: &LiveChat| c.shown_state().is_none_or(|s| s.resting());
        match self.chat() {
            // The server resumes a session for these: on a tab that isn't
            // awake that would start a CLI outside the chat.
            Some(chat) if resumes(&req.url) && asleep(&chat) => closed(),
            Some(chat) => chat.fetch(req),
            None => closed(),
        }
    }
}

/// The session routes that resume a session that isn't live.
fn resumes(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or_default();
    let Some((_, tail)) = path
        .strip_prefix("/api/sessions/")
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    matches!(
        tail,
        "context" | "stream" | "usage-behaviors" | "clear-todos"
    ) || tail.starts_with("todos/")
}

// ------------------------------------------------------------ the seams

thread_local! {
    static ENTRIES_MADE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many [`workspace_entry`]s this thread made (tests).
#[doc(hidden)]
pub fn workspace_entries_made() -> u64 {
    ENTRIES_MADE.with(std::cell::Cell::get)
}

/// A workspace as the status line's chip reads it (`WorkspaceIcon`).
pub fn workspace_entry(w: &Workspace) -> WorkspaceEntry {
    ENTRIES_MADE.with(|n| n.set(n.get() + 1));
    let mark = match w.icon() {
        _ if w.is_customization() => Mark::Wand {
            color: match w.icon() {
                WorkspaceIcon::Letter { color, .. } => Some(color),
                WorkspaceIcon::Image { .. } => None,
            },
        },
        WorkspaceIcon::Letter { color, .. } => Mark::Letter {
            letter: w.letter(),
            color,
        },
        WorkspaceIcon::Image { .. } => Mark::Image { letter: w.letter() },
    };
    WorkspaceEntry {
        id: w.id.clone(),
        name: w.display_name(),
        root_path: w.root_path.clone(),
        mark,
        defaults: w.extra.get("defaults").cloned().unwrap_or(Value::Null),
    }
}

/// What ChatSurface passes the status line from the page: the route's
/// workspace (`activeWorkspace`), every workspace and the selected one
/// (`useWorkspaces`), their read icons, focus (`useFocusMode`, its toggle
/// wired), the notification permission (the desktop's: granted), the
/// cached verbosity and the shown tab.
pub fn host(shell: &Shell) -> StatusHost {
    host_of(
        shell,
        shell.state().route().workspace(),
        shell.chat_tab(),
        card_shown(shell),
    )
}

/// [`host`] for a chat of `workspace` showing `tab`, whose rail's card is
/// on screen or not.
pub(crate) fn host_of(
    shell: &Shell,
    workspace: Option<&str>,
    tab: Option<String>,
    card_shown: bool,
) -> StatusHost {
    let state = shell.state();
    let ws = workspace.and_then(|id| state.workspaces().iter().find(|w| w.id == id));
    let icons = state
        .workspaces()
        .iter()
        .filter_map(|w| shell.icon_image(&w.id).map(|i| (w.id.clone(), i)))
        .collect();
    StatusHost {
        workspace: ws.map(workspace_entry),
        workspaces: state.status_entries(),
        active_id: state.active_workspace().map(|w| w.id.clone()),
        icons,
        focus: match state.focus() {
            FocusLevel::Off => Focus::Off,
            FocusLevel::Focus => Focus::Focus,
            FocusLevel::Zen => Focus::Zen,
        },
        cycle_focus: true,
        // The other platforms show none yet (GF11).
        notifications: Some(if cfg!(target_os = "macos") {
            Permission::Granted
        } else {
            Permission::Unsupported
        }),
        verbose_cache: ws.and_then(|w| {
            shell
                .store()
                .get(&claudius_status::verbose::cache_key(&w.id))
                .map(str::to_owned)
        }),
        tab,
        card_shown,
    }
}

/// The rail's SessionCard is on screen (`with_rail`'s rule: a live chat
/// on the shown workspace with a tab open, focus off, the rail made), so
/// the model picker opens under its header (U09p). Over the fixture the
/// rail, when made, is the shown tab's (T07b2a3, `screens.rs`'s
/// `rail_mounted`).
pub fn card_shown(shell: &Shell) -> bool {
    let state = shell.state();
    let chat = !state.is_live_chat() || shell.shown_live_chat().is_some();
    chat && shell.chat_tab().is_some()
        && state.effective_focus() == FocusLevel::Off
        && shell.rail_view().is_some()
}

/// The level the transcript draws at (ChatSurface.tsx:420,
/// `effectiveVerbose = isFocus ? "ultra-compact" : verbose.verbose`):
/// focus and zen (`isFocus` is true for both) force ultra-compact over the
/// stored level, which leaving focus restores.
pub fn effective_verbose(focus: FocusLevel, level: Verbose) -> Verbose {
    match focus {
        FocusLevel::Off => level,
        FocusLevel::Focus | FocusLevel::Zen => Verbose::UltraCompact,
    }
}

/// The verbosity the page holds (`useVerbose(contextId).verbose`): the
/// status line's (its selector's level, reconciled with the server), else
/// the route workspace's cached level (`readCache`, else the default).
pub fn page_verbose(shell: &Shell, cx: &App) -> Verbose {
    if let Some(v) = shell.status_view() {
        return v.read(cx).verbose_level();
    }
    let cached = shell
        .state()
        .route()
        .workspace()
        .and_then(|id| shell.store().get(&verbose::cache_key(id)));
    verbose::read_cache(cached).unwrap_or_default()
}

/// [`page_verbose`] for a chat of `workspace` (the hook's `contextId`): a
/// pop-out's may not be the page's.
fn verbose_in(shell: &Shell, workspace: Option<&str>, cx: &App) -> Verbose {
    if workspace.is_none() || workspace == shell.state().route().workspace() {
        return page_verbose(shell, cx);
    }
    let cached = workspace.and_then(|id| shell.store().get(&verbose::cache_key(id)));
    verbose::read_cache(cached).unwrap_or_default()
}

/// Every pane's transcript follows the display settings: the level (U09k:
/// `MessageList`'s `verbose={effectiveVerbose}`, ChatSurface.tsx:2739), the
/// clock options (U22f4a3: `ClockOptionsProvider`, :2314), the pills'
/// (GF45). Each shell render does it: a change in the status line (a pick,
/// the server's level) re-renders the shell around it, as a focus change
/// does.
pub(crate) fn sync_transcripts(shell: &mut Shell, cx: &mut Context<Shell>) {
    sync_transcript(shell, PaneId::Main, cx);
    sync_transcript(shell, PaneId::Split, cx);
    let now = Display {
        focus: shell.state().focus(),
        verbose: page_verbose(shell, cx),
        clock: page_clock_options(shell, cx),
        pills: crate::pill_host::settings(shell),
        cards: crate::card_host::settings(shell),
        size: shell.chat_size(),
        todos: crate::chat_surface_banners::todos_expanded(shell),
    };
    if shell.display.as_ref() == Some(&now) {
        return;
    }
    shell.display = Some(now);
    for window in shell.detached_chats.values().map(|e| e.window) {
        shell.tell_pop_out(window, cx);
    }
}

impl Shell {
    /// Brings the pop-out in `window` in step, in an update of its own
    /// window: GPUI takes a view updated in this one's frame for this
    /// window's.
    pub(crate) fn tell_pop_out(&self, window: AnyWindowHandle, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |s, cx| s.sync_detached(window, cx));
            });
        });
    }

    /// `at`'s notices show something else now.
    pub(crate) fn notices_changed(&self, at: PaneId, cx: &mut Context<Self>) {
        cx.notify();
        if let PaneId::Window(id) = at {
            let mut open = self.detached_chats.values().map(|e| e.window);
            if let Some(window) = open.find(|w| w.window_id() == id) {
                self.tell_pop_out(window, cx);
            }
        }
    }
}

/// What the transcripts were last set to; a pop-out is told of a change.
#[derive(PartialEq)]
pub(crate) struct Display {
    focus: FocusLevel,
    verbose: Verbose,
    clock: claudius_chat::ClockOptions,
    pills: (bool, bool),
    cards: (bool, &'static str, &'static str),
    size: claudius_theme::chat::ChatSize,
    /// Whether the to-do banners are open.
    todos: bool,
}

/// [`sync_transcripts`] for the one in `at`.
pub(crate) fn sync_transcript(shell: &Shell, at: PaneId, cx: &mut Context<Shell>) {
    let Some(pane) = shell.pane(at, cx) else {
        return;
    };
    let Some(view) = pane.view.clone() else {
        return;
    };
    let level = effective_verbose(
        shell.state().focus(),
        verbose_in(shell, pane.workspace.as_deref(), cx),
    );
    let clock = page_clock_options(shell, cx);
    view.update(cx, |v, cx| {
        v.set_verbose(level, cx);
        v.set_clock_options(clock, cx);
    });
    crate::pill_host::sync_pane(shell, &pane, &view, cx);
}

/// The clock options the status line resolved from user settings (U09c,
/// U22f4a3): `timeFormat` / `timeZone`, else the locale default.
pub fn page_clock_options(shell: &Shell, cx: &App) -> claudius_chat::ClockOptions {
    shell
        .status_view()
        .map(|v| v.read(cx).settings().clock.clone())
        .unwrap_or_default()
}

impl Shell {
    /// The Compact of `at`'s status line (U09h): `startCompaction`'s
    /// `handleSend("/compact")` (ChatSurface.tsx:2158), the composer's own
    /// send path, as a typed `/compact` takes it (the box untouched).
    fn compact_session_in(&mut self, at: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(composer) = self.pane(at, cx).and_then(|p| p.composer) {
            composer.update(cx, |c, cx| {
                c.send_from_page(claudius_status::compact::COMPACT_TEXT, window, cx)
            });
        }
    }

    /// Shift+Tab (U09d, ChatSurface.tsx:1199): on the chat page, in the empty
    /// box or with nothing focused, cycles the permission mode
    /// (`nextPermissionMode`, through the status line). `true`: it took
    /// the key.
    pub fn shift_tab(
        &mut self,
        chord: bool,
        in_field: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.shift_tab_in(PaneId::Main, chord, in_field, window, cx)
    }

    /// [`Self::shift_tab`] on the chat of `pane` (`paneActiveRef`).
    pub(crate) fn shift_tab_in(
        &mut self,
        pane: PaneId,
        chord: bool,
        in_field: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = self.pane(pane, cx) else {
            return false;
        };
        let status = self.status_view().filter(|_| self.state.on_chat());
        let (in_box, box_empty) = p.composer.as_ref().map_or((false, true), |c| {
            let c = c.read(cx);
            (
                c.editor().read(cx).focus_handle(cx).is_focused(window),
                c.model().value().is_empty(),
            )
        });
        // The window's own handle is "nothing focused".
        let root = match pane {
            PaneId::Window(id) => self.detached_view(id).map(|v| v.read(cx).root_focus()),
            _ => Some(self.focus.clone()),
        };
        let focused = window.focused(cx);
        let on_control = !in_box && focused.is_some() && focused != root;
        let rule = crate::shortcuts::shift_tab(crate::shortcuts::ShiftTabTarget {
            chord,
            on_chat: match pane {
                PaneId::Main => status.is_some(),
                _ => p.tab.is_some(),
            },
            in_box,
            box_empty,
            in_field,
            on_control,
        });
        if pane != PaneId::Main {
            if rule != crate::shortcuts::ShiftTab::Cycle {
                return false;
            }
            // The settings are the workspace's, which the status line read.
            let disabled = self
                .status_view()
                .map(|v| v.read(cx).settings().disabled_modes())
                .unwrap_or_default();
            let mode = p.read(|s| claudius_status::line::StatusProps::of(s).permission_mode);
            let waking = p.chat.as_ref().is_some_and(|c| c.snapshot().is_waking());
            if let Some(mode) = mode.filter(|m| m != modes::UNKNOWN_MODE.mode && !waking) {
                let next = modes::next_permission_mode(&mode, &disabled);
                p.act(Box::new(move |s, env| s.set_permission_mode(next, env)));
            }
            return true;
        }
        match (rule, status) {
            (crate::shortcuts::ShiftTab::Cycle, Some(v)) => v.update(cx, |v, cx| v.cycle_mode(cx)),
            _ => false,
        }
    }

    /// What the status line in `at` asked: its links open in the main window,
    /// its sessions and its overlays in `at`.
    pub(crate) fn on_status_event_in(
        &mut self,
        at: PaneId,
        ev: &StatusEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            _ if at == PaneId::Main => self.on_status_event(ev, window, cx),
            StatusEvent::Navigate(url) => self.open_page(at, url, cx),
            StatusEvent::SwitchSession(id) => self.open_session_in(at, id, cx),
            StatusEvent::NewSession => {
                let act = crate::chat_surface_banners::SurfaceBannerAct::CreateNewSession;
                self.surface_banner_act_in(at, act, cx);
            }
            StatusEvent::OpenContext => {
                self.open_overlay_in(at, "context", window, cx);
            }
            StatusEvent::OpenCost => {
                self.open_overlay_in(at, "cost", window, cx);
            }
            _ => self.on_status_event(ev, window, cx),
        }
    }

    /// What the status line asked of the page (U09c, U28b).
    pub(crate) fn on_status_event(
        &mut self,
        ev: &StatusEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            StatusEvent::Navigate(url) => self.open_url(url, cx),
            // `setOpenTabs(… id)` + `switchSession(id)`: the strip binds
            // the tab, and a live chat switches with it (`sync_chat`).
            StatusEvent::SwitchSession(id) => {
                let effects = self.state.select_tab(id);
                self.run(effects, cx);
            }
            StatusEvent::NewSession => {
                let effects = self.state.new_tab();
                self.run(effects, cx);
            }
            StatusEvent::CycleFocus => {
                self.state.cycle_focus();
                self.persist_ui();
                cx.notify();
            }
            StatusEvent::RefreshWorkspaces => {
                let fut = self.data.workspaces();
                cx.spawn(async move |this, cx| {
                    let Ok(list) = fut.await else { return };
                    this.update(cx, |this, cx| {
                        let effects = this.state.workspaces_loaded(list);
                        this.run(effects, cx);
                    })
                    .ok();
                })
                .detach();
            }
            StatusEvent::Store { key, value } => self.store.set(key, value),
            // `sendTestNotification()`: the desktop bridge's
            // `notifications.show`, the notifications center's OS seam
            // (U15a; the OS delivery is U15b's). The menu shows "Sent".
            StatusEvent::TestNotification { title, body } => {
                self.send_test_notification(title, body, cx)
            }
            StatusEvent::OpenContext => {
                self.open_named_overlay("context", window, cx);
            }
            StatusEvent::OpenCost => {
                self.open_named_overlay("cost", window, cx);
            }
        }
    }
}

// ---------------------------------------------------------- fixture mode

/// The status line over the fixture (U09e): the shown tab's session from
/// the fixture's rows (ready; working while the row runs), the rows as the
/// session list, and demo replies for the status line's own requests (the
/// model list, the agents, the context reading, the notification prefs,
/// the workspaces). Actions change the shown state and are recorded.
///
/// Over the chat route's transcripts ([`Self::following`], T07b2c) a
/// session they hold reads as its replayed state, as a live chat's status
/// line reads the chat's own: its turn (working or idle, its timer, the
/// tool running, the hook blocking it), its cost and tokens, the last
/// turn's end; and the model, mode and cwd it reported, which the
/// pickers then change.
pub struct FixtureShellStatus {
    chat: Arc<FixtureStatus>,
    fixture: FixtureShellData,
    transcripts: Option<Arc<dyn TranscriptSource>>,
    shown: Arc<Mutex<Option<String>>>,
}

impl FixtureShellStatus {
    pub fn new(fixture: FixtureShellData) -> Arc<Self> {
        Self::over(fixture, None)
    }

    /// Following the transcripts the chat route draws (`main.rs`'s, the
    /// site shots').
    pub fn following(
        fixture: FixtureShellData,
        transcripts: Arc<dyn TranscriptSource>,
    ) -> Arc<Self> {
        Self::over(fixture, Some(transcripts))
    }

    fn over(
        fixture: FixtureShellData,
        transcripts: Option<Arc<dyn TranscriptSource>>,
    ) -> Arc<Self> {
        Arc::new(FixtureShellStatus {
            chat: FixtureStatus::with_state(None),
            fixture,
            transcripts,
            shown: Arc::new(Mutex::new(None)),
        })
    }

    /// The recorded chat (its effects and requests, for the tests).
    pub fn chat(&self) -> &Arc<FixtureStatus> {
        &self.chat
    }

    /// The session the fixture shows, as the chat would hold it.
    fn state_for(&self, id: &str) -> ChatState {
        let fixture = self.fixture.snapshot();
        let row = fixture.sessions.iter().find(|s| s.id == id);
        let mut s = ChatState::new(format!("tab-{id}"));
        s.session_id = Some(id.to_owned());
        s.ready = true;
        s.replaying = false;
        s.pending = row.is_some_and(|r| r.status == Some(crate::data::LiveStatus::Running));
        s.model = json!(
            row.and_then(|r| r.model.clone())
                .unwrap_or_else(|| "claude-opus-4-5".into())
        );
        s.cwd = row.map_or(Value::Null, |r| json!(r.cwd));
        s.sessions = fixture
            .sessions
            .iter()
            .filter_map(|r| serde_json::to_value(r).ok())
            .collect();
        s.usage = json!({ "totalCostUsd": 0.4213, "outputTokens": 18_400 });
        s.last_turn_completed_at = row.map(|r| r.created_at + 540_000.0);
        if let Some(t) = &self.transcripts {
            t.read(id, &mut |replayed| reported(&mut s, replayed));
        }
        s
    }

    /// The shown session's replayed state, when the transcripts hold it.
    fn replayed(&self) -> Option<(Arc<dyn TranscriptSource>, String)> {
        let t = self.transcripts.clone()?;
        let id = self.shown.lock().unwrap().clone()?;
        Some((t, id))
    }
}

/// What the session reported when the tab is shown: the model, the
/// permission mode and the cwd (`init`, `model_changed`), each when it
/// has one. The pickers change them from there.
fn reported(s: &mut ChatState, replayed: &ChatState) {
    if replayed.model.is_string() {
        s.model = replayed.model.clone();
    }
    if replayed.permission_mode.is_some() {
        s.permission_mode = replayed.permission_mode.clone();
    }
    if replayed.cwd.is_string() {
        s.cwd = replayed.cwd.clone();
    }
}

/// What the session's turns move, read fresh each time: the turn (working
/// or idle, since when, the tool running, the hook blocking it, a retry,
/// the background tasks), its cost and tokens, the last turn's end, the
/// prompt cache's clock, the compactions and the worktree.
fn turn(s: &mut ChatState, replayed: &ChatState) {
    s.pending = replayed.pending;
    s.turn_started_at = replayed.turn_started_at;
    s.last_turn_completed_at = replayed.last_turn_completed_at;
    s.background_tasks = replayed.background_tasks.clone();
    s.running_hook = replayed.running_hook.clone();
    s.tool_history = replayed.tool_history.clone();
    s.api_retry = replayed.api_retry.clone();
    s.usage = replayed.usage.clone();
    s.prompt_cache_touched_at = replayed.prompt_cache_touched_at;
    s.observed_prompt_cache_ttl = replayed.observed_prompt_cache_ttl;
    s.system_entries = replayed.system_entries.clone();
    s.agent_cwd = replayed.agent_cwd.clone();
}

/// The status line of the chat in `at`: its Clear (U07j) and Compact (U09h)
/// go through the shell.
pub(crate) fn view(
    shell: WeakEntity<Shell>,
    at: PaneId,
    target: Arc<dyn StatusTarget>,
    theme: ThemeName,
    host: StatusHost,
    cx: &mut App,
) -> Entity<StatusLineView> {
    cx.new(|cx| {
        let mut v = StatusLineView::new(target, theme, cx);
        let compact = shell.clone();
        v.set_on_clear(
            move |window, cx| {
                let _ = shell.update(cx, |s, cx| s.clear_session_in(at, window, cx));
            },
            cx,
        );
        v.set_on_compact(
            move |window, cx| {
                let _ = compact.update(cx, |s, cx| s.compact_session_in(at, window, cx));
            },
            cx,
        );
        v.set_host(host, cx);
        v
    })
}

/// The `<id>` of `/api/workspaces/<id>` (not a sub-route like `/icon`).
fn workspace_id_of(url: &str) -> Option<&str> {
    url.strip_prefix("/api/workspaces/")
        .filter(|id| !id.is_empty() && !id.contains('/') && !id.contains('?'))
}

impl StatusTarget for FixtureShellStatus {
    fn read(&self, f: &mut dyn FnMut(&ChatState)) -> bool {
        let Some((transcripts, id)) = self.replayed() else {
            return self.chat.read(f);
        };
        let Some(mut s) = self.chat.state() else {
            return false;
        };
        transcripts.read(&id, &mut |replayed| turn(&mut s, replayed));
        f(&s);
        true
    }

    fn act(&self, f: Act) {
        self.chat.act(f);
    }

    /// The chat's changes, and the shown session's transcript's.
    fn changes(&self) -> BoxStream<'static, ()> {
        let own = self.chat.changes();
        let Some(t) = &self.transcripts else {
            return own;
        };
        let shown = self.shown.clone();
        let replayed = t.subscribe().filter_map(move |c| {
            let hit = shown.lock().unwrap().as_deref() == Some(c.session_id.as_str());
            futures::future::ready(hit.then_some(()))
        });
        futures::stream::select(own, replayed).boxed()
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        if let Some(id) = workspace_id_of(&req.url)
            && matches!(req.method, "GET" | "PATCH")
        {
            match self.fixture.workspace(id) {
                Some(w) => self.chat.reply(
                    &req.url,
                    200,
                    serde_json::to_value(w).unwrap_or(Value::Null),
                ),
                None => self
                    .chat
                    .reply(&req.url, 404, json!({ "error": "Workspace not found" })),
            }
        }
        self.chat.fetch(req)
    }

    fn show(&self, session: Option<&str>) {
        let mut shown = self.shown.lock().unwrap();
        if shown.as_deref() == session {
            return;
        }
        *shown = session.map(str::to_owned);
        let Some(id) = session else {
            self.chat.set_state(None);
            return;
        };
        for (url, body) in [
            (
                format!("/api/sessions/{id}/model"),
                json!({ "models": [
                    { "value": "claude-opus-4-5", "displayName": "Opus 4.5", "description": "Most capable", "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high"], "supportsFastMode": true },
                    { "value": "claude-sonnet-4-5", "displayName": "Sonnet 4.5", "description": "Fast and capable" },
                ] }),
            ),
            (
                format!("/api/sessions/{id}/agents"),
                json!({ "agents": [
                    { "name": "code-reviewer", "description": "Independent review of the current branch", "model": "sonnet" },
                    { "name": "docs-writer", "description": "Drafts READMEs and changelogs from the code" },
                ] }),
            ),
            (
                format!("/api/sessions/{id}/context?detail=summary"),
                json!({ "percentage": 38 }),
            ),
            (
                format!("/api/sessions/{id}/notification-prefs"),
                json!({ "sessionId": id, "blocked": false, "snoozeUntil": null }),
            ),
        ] {
            self.chat.reply(&url, 200, body);
        }
        self.chat.set_state(Some(self.state_for(id)));
    }
}

#[cfg(test)]
mod tests {
    use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
    use claudius_status::notify::workspace_enabled;
    use claudius_workspaces_ui::fixture::WorkspaceStore as _;

    use super::*;

    fn fetch(status: &FixtureShellStatus, method: &'static str, url: &str) -> FetchOutcome {
        status
            .fetch(FetchRequest {
                id: FetchId(1),
                method,
                url: url.to_owned(),
                headers: Vec::new(),
                body: None,
            })
            .try_recv()
            .expect("fixture fetch resolves synchronously")
            .expect("fixture fetch sends an outcome")
    }

    #[test]
    fn fixture_status_reads_workspace_updates_live() {
        let fixture = FixtureShellData::builtin();
        let status = FixtureShellStatus::new(fixture.clone());
        let id = fixture.snapshot().workspaces.workspaces[0].id.clone();
        let url = format!("/api/workspaces/{id}");

        let before = fetch(&status, "GET", &url);
        let FetchOutcome::Response {
            status: code,
            ref body,
        } = before
        else {
            panic!("expected 200 response, got {before:?}");
        };
        assert_eq!(code, 200);
        let before_json: Value = serde_json::from_str(body).unwrap();
        assert!(workspace_enabled(&before_json["defaults"]));

        // Save through WorkspaceStore::edit, as the Workspace page does.
        fixture.edit(&mut |list| {
            let ws = list
                .iter_mut()
                .find(|w| w.get("id").and_then(Value::as_str) == Some(id.as_str()))
                .expect("workspace in fixture");
            let defaults = ws
                .as_object_mut()
                .unwrap()
                .entry("defaults")
                .or_insert_with(|| json!({}));
            defaults["verbose"] = json!("compact");
            defaults["notifications"] = json!({ "enabled": false });
        });

        let after = fetch(&status, "GET", &url);
        assert_eq!(verbose::server_level(&after), Some(Verbose::Compact));
        let FetchOutcome::Response { status: code, body } = after else {
            panic!("expected 200 response");
        };
        assert_eq!(code, 200);
        let after_json: Value = serde_json::from_str(&body).unwrap();
        assert!(!workspace_enabled(&after_json["defaults"]));
    }

    #[test]
    fn fixture_status_reflects_created_and_deleted_workspaces() {
        let fixture = FixtureShellData::builtin();
        let status = FixtureShellStatus::new(fixture.clone());
        let existing = fixture.snapshot().workspaces.workspaces[0].id.clone();

        // Deleting a workspace turns subsequent GETs into 404.
        fixture.edit(&mut |list| {
            list.retain(|w| w.get("id").and_then(Value::as_str) != Some(existing.as_str()));
        });
        let deleted = fetch(&status, "GET", &format!("/api/workspaces/{existing}"));
        assert!(matches!(
            deleted,
            FetchOutcome::Response { status: 404, .. }
        ));

        // Creating a workspace after startup makes it immediately readable.
        let new_id = "wks_created_after_start";
        fixture.edit(&mut |list| {
            list.push(json!({
                "id": new_id,
                "name": "Fresh",
                "rootPath": "/tmp/fresh",
                "icon": { "kind": "letter", "value": "F" },
                "defaults": { "verbose": "verbose", "notifications": { "enabled": false } }
            }));
        });
        let created = fetch(&status, "GET", &format!("/api/workspaces/{new_id}"));
        assert_eq!(verbose::server_level(&created), Some(Verbose::Verbose));
    }

    #[test]
    fn fixture_status_handles_workspace_patch_without_prior_get() {
        let fixture = FixtureShellData::builtin();
        let status = FixtureShellStatus::new(fixture.clone());
        let id = fixture.snapshot().workspaces.workspaces[0].id.clone();
        let url = format!("/api/workspaces/{id}");

        let outcome = fetch(&status, "PATCH", &url);
        assert!(matches!(
            outcome,
            FetchOutcome::Response { status: 200, .. }
        ));
        assert!(
            status
                .chat()
                .requests()
                .iter()
                .any(|(m, u, _)| m == "PATCH" && u == &url)
        );
    }

    #[test]
    fn fixture_status_state_for_clears_replaying() {
        let fixture = FixtureShellData::builtin();
        let status = FixtureShellStatus::new(fixture.clone());
        let id = fixture.snapshot().sessions[0].id.clone();

        status.show(Some(&id));
        let mut seen = None;
        assert!(status.read(&mut |s| seen = Some((s.ready, s.replaying))));
        assert_eq!(seen, Some((true, false)));
    }

    #[test]
    fn a_resting_tabs_state_is_copied_once_until_a_part_changes() {
        let mut picture = ChatState::new("t");
        picture.session_id = Some("s".into());
        let picture = Arc::new(picture);
        let page = Arc::new(ChatState::new("t"));
        let mut kept = None;
        let before = resting_merges();
        let first = merged(&mut kept, &picture, &page);
        assert_eq!(first.session_id.as_deref(), Some("s"));
        for _ in 0..10 {
            assert!(Arc::ptr_eq(&first, &merged(&mut kept, &picture, &page)));
        }
        assert_eq!(resting_merges() - before, 1);
        for (picture, page) in [
            (Arc::new(ChatState::clone(&picture)), page.clone()),
            (picture.clone(), Arc::new(ChatState::new("t"))),
        ] {
            assert!(!Arc::ptr_eq(&first, &merged(&mut kept, &picture, &page)));
        }
        assert_eq!(resting_merges() - before, 3);
    }

    // ---- following the transcripts (T07b2c)

    use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
    use claudius_chat::script::Script;
    use claudius_status::line::StatusProps;
    use futures::FutureExt as _;

    /// A session not in the fixture's rows, only in the transcripts.
    const REPLAYED: &str = "7b2c0000-1111-4222-8333-444455556666";

    /// Its log: bound, the CLI's `init` on Sonnet in plan mode, a prompt
    /// and its turn running; then, held back, the reply, the result and
    /// the turn's end.
    fn replayed_session() -> Arc<FixtureTranscripts> {
        let mut s = Script::new(REPLAYED, DEMO_START_MS);
        s.ready()
            .replay_done()
            .event(
                json!({"type": "sdk", "message": {"type": "system", "subtype": "init",
                "uuid": "sys-1", "session_id": REPLAYED, "model": "claude-sonnet-4-6",
                "permissionMode": "plan", "cwd": "/Users/demo/src/claudius"}}),
            )
            .user("Port the status line.")
            .running(true);
        let history = s.take();
        s.text("msg_1", "Ported.").result().running(false);
        let transcripts = Arc::new(FixtureTranscripts::new());
        transcripts.insert_streaming(REPLAYED, &history, s.lines());
        transcripts
    }

    fn props(status: &FixtureShellStatus) -> StatusProps {
        let mut out = None;
        assert!(status.read(&mut |s| out = Some(StatusProps::of(s))));
        out.unwrap()
    }

    /// Over the transcripts the shown session reads as its log left it,
    /// as a live chat's line reads the chat's state: the turn running
    /// since its `turn_status`, on the model and mode `init` reported, its
    /// cost and tokens none yet (not the rows' demo figures); then each
    /// event that lands wakes the line, and the result and the turn's end
    /// read as they replay.
    #[test]
    fn following_reads_the_shown_sessions_turn_cost_and_model() {
        let transcripts = replayed_session();
        let status =
            FixtureShellStatus::following(FixtureShellData::builtin(), transcripts.clone());
        let mut changes = status.changes();
        status.show(Some(REPLAYED));
        while changes.next().now_or_never().is_some() {}

        let p = props(&status);
        assert_eq!(p.session_id.as_deref(), Some(REPLAYED));
        assert!(p.ready && p.pending, "the turn runs: {p:?}");
        assert_eq!(p.turn_started_at, Some(DEMO_START_MS + 5_000.));
        assert_eq!(p.model.as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(p.permission_mode, "plan");
        assert_eq!(p.session_root.as_deref(), Some("/Users/demo/src/claudius"));
        assert_eq!((p.total_cost_usd, p.output_tokens), (None, None));
        assert_eq!(p.last_turn_completed_at, None);

        // The reply, its result, the turn's end: each wakes the line.
        for _ in 0..3 {
            assert!(transcripts.advance(REPLAYED));
            assert_eq!(changes.next().now_or_never(), Some(Some(())));
        }
        let p = props(&status);
        assert!(!p.pending, "the turn ended: {p:?}");
        assert_eq!(p.turn_started_at, None);
        let mut replayed = None;
        transcripts.read(REPLAYED, &mut |s| replayed = Some(StatusProps::of(s)));
        let replayed = replayed.unwrap();
        assert!(
            replayed.total_cost_usd.is_some_and(|c| c > 0.),
            "{replayed:?}"
        );
        assert_eq!(p.total_cost_usd, replayed.total_cost_usd);
        assert_eq!(p.output_tokens, replayed.output_tokens);
        assert_eq!(p.last_turn_completed_at, replayed.last_turn_completed_at);
        assert!(p.last_turn_completed_at.is_some());
    }

    /// Another session's transcript moving doesn't wake the line; a
    /// session the transcripts don't hold reads its row, as without them.
    #[test]
    fn following_reads_only_the_shown_session() {
        let transcripts = replayed_session();
        let fixture = FixtureShellData::builtin();
        let row = fixture.snapshot().sessions[0].id.clone();
        let status = FixtureShellStatus::following(fixture.clone(), transcripts.clone());
        let mut changes = status.changes();
        status.show(Some(&row));
        while changes.next().now_or_never().is_some() {}

        assert!(transcripts.advance(REPLAYED));
        assert_eq!(changes.next().now_or_never(), None, "not the shown session");
        let rows_only = FixtureShellStatus::new(fixture);
        rows_only.show(Some(&row));
        assert_eq!(props(&status), props(&rows_only));
    }

    /// The model picker's pick stays the line's while the turn moves on
    /// (the log reported Sonnet; its later events don't put it back).
    #[test]
    fn following_keeps_the_pickers_model() {
        let transcripts = replayed_session();
        let status =
            FixtureShellStatus::following(FixtureShellData::builtin(), transcripts.clone());
        status.show(Some(REPLAYED));
        status.act(Box::new(|s, env| {
            s.set_model(Some("claude-opus-4-5"), None, env)
        }));
        assert!(transcripts.advance(REPLAYED));
        assert_eq!(props(&status).model.as_deref(), Some("claude-opus-4-5"));
    }
}
