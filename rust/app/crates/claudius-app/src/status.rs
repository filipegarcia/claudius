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
//! the shown tab's session from the fixture's rows, its requests answered
//! with demo replies.

use std::sync::{Arc, Mutex};

use claudius_chat::verbose::Verbose;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_status::notify::Permission;
use claudius_status::seams::{Focus, Mark, WorkspaceEntry};
use claudius_status::target::closed;
use claudius_status::verbose;
use claudius_status::{Act, FixtureStatus, StatusEvent, StatusHost, StatusTarget};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::channel::oneshot;
use futures::stream::BoxStream;
use gpui_kit::{App, Context, Focusable as _, Window};
use serde_json::{Value, json};

use crate::chat::LiveChat;
use crate::data::{Workspace, WorkspaceIcon};
use crate::fixture::FixtureShellData;
use crate::nav::FocusLevel;
use crate::shell::Shell;

#[derive(Default)]
struct Inner {
    chat: Option<LiveChat>,
    subscribers: Vec<UnboundedSender<()>>,
}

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
}

impl StatusTarget for LiveStatus {
    fn read(&self, f: &mut dyn FnMut(&ChatState)) -> bool {
        let Some(chat) = self.chat().filter(|c| !c.is_resting()) else {
            return false;
        };
        f(&chat.state());
        true
    }

    fn act(&self, f: Act) {
        if let Some(chat) = self.chat().filter(|c| !c.is_resting()) {
            chat.act(move |s, env| f(s, env));
        }
    }

    fn changes(&self) -> BoxStream<'static, ()> {
        let (tx, rx) = unbounded();
        self.inner.lock().unwrap().subscribers.push(tx);
        rx.boxed()
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        match self.chat().filter(|c| !c.is_resting()) {
            Some(chat) => chat.fetch(req),
            None => closed(),
        }
    }
}

// ------------------------------------------------------------ the seams

/// A workspace as the status line's chip reads it (`WorkspaceIcon`).
pub fn workspace_entry(w: &Workspace) -> WorkspaceEntry {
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
        name: w.name.clone(),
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
    let state = shell.state();
    let ws = state
        .route()
        .workspace()
        .and_then(|id| state.workspaces().iter().find(|w| w.id == id));
    let icons = state
        .workspaces()
        .iter()
        .filter_map(|w| shell.icon_image(&w.id).map(|i| (w.id.clone(), i)))
        .collect();
    StatusHost {
        workspace: ws.map(workspace_entry),
        workspaces: state.workspaces().iter().map(workspace_entry).collect(),
        active_id: state.active_workspace().map(|w| w.id.clone()),
        icons,
        focus: match state.focus() {
            FocusLevel::Off => Focus::Off,
            FocusLevel::Focus => Focus::Focus,
            FocusLevel::Zen => Focus::Zen,
        },
        cycle_focus: true,
        notifications: Some(Permission::Granted),
        verbose_cache: ws.and_then(|w| {
            shell
                .store()
                .get(&claudius_status::verbose::cache_key(&w.id))
                .map(str::to_owned)
        }),
        tab: shell.chat_tab(),
        card_shown: card_shown(shell),
    }
}

/// The rail's SessionCard is on screen (`with_rail`'s rule: a live chat
/// on the shown workspace with a tab open, focus off, the rail made), so
/// the model picker opens under its header (U09p).
pub fn card_shown(shell: &Shell) -> bool {
    let state = shell.state();
    let ws = state.active_workspace().map(|w| w.id.as_str());
    shell
        .live_chat()
        .is_some_and(|l| !l.is_resting() && Some(l.workspace_id()) == ws)
        && shell.chat_tab().is_some()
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

/// The shown transcript follows the level (U09k): `MessageList`'s
/// `verbose={effectiveVerbose}` (ChatSurface.tsx:2739), set on the bound
/// tab's view before it draws, live and over the fixture. Each shell
/// render does it: a change in the status line (a pick, the server's
/// level) re-renders the shell around it, as a focus change does.
pub(crate) fn sync_transcript_verbose(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(view) = shell.chat_tab().and_then(|t| shell.chat_view(&t)) else {
        return;
    };
    let level = effective_verbose(shell.state().focus(), page_verbose(shell, cx));
    view.update(cx, |v, cx| v.set_verbose(level, cx));
}

/// The clock options the status line resolved from user settings (U09c,
/// U22f4a3): `timeFormat` / `timeZone`, else the locale default.
pub fn page_clock_options(shell: &Shell, cx: &App) -> claudius_chat::ClockOptions {
    shell
        .status_view()
        .map(|v| v.read(cx).settings().clock.clone())
        .unwrap_or_default()
}

/// The shown transcript follows the status line's clock options (U22f4a3):
/// `ClockOptionsProvider` (ChatSurface.tsx:2314), set on the bound tab's
/// view before it draws and whenever the status line notifies.
pub(crate) fn sync_transcript_clock(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(view) = shell.chat_tab().and_then(|t| shell.chat_view(&t)) else {
        return;
    };
    let clock = page_clock_options(shell, cx);
    view.update(cx, |v, cx| v.set_clock_options(clock, cx));
}

impl Shell {
    /// The status line's Compact (U09h): `startCompaction`'s
    /// `handleSend("/compact")` (ChatSurface.tsx:2158), the composer's own
    /// send path, as a typed `/compact` takes it (the box untouched).
    pub fn compact_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(composer) = self.composer() {
            composer.update(cx, |c, cx| {
                c.send_from_page(claudius_status::compact::COMPACT_TEXT, window, cx)
            });
        }
    }

    /// Shift+Tab (U09d, ChatSurface.tsx:1199): on the chat page, outside a
    /// text field with text, cycles the permission mode
    /// (`nextPermissionMode`, through the status line). `true`: it took
    /// the key.
    pub fn shift_tab(
        &mut self,
        chord: bool,
        in_field: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let status = self.status_view().filter(|_| self.state.on_chat());
        let (in_box, box_empty) = self.composer().map_or((false, true), |c| {
            let c = c.read(cx);
            (
                c.editor().read(cx).focus_handle(cx).is_focused(window),
                c.model().value().is_empty(),
            )
        });
        let rule = crate::shortcuts::shift_tab(crate::shortcuts::ShiftTabTarget {
            chord,
            on_chat: status.is_some(),
            in_box,
            box_empty,
            in_field,
        });
        match (rule, status) {
            (crate::shortcuts::ShiftTab::Cycle, Some(v)) => v.update(cx, |v, cx| v.cycle_mode(cx)),
            _ => false,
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
pub struct FixtureShellStatus {
    chat: Arc<FixtureStatus>,
    fixture: FixtureShellData,
    shown: Mutex<Option<String>>,
}

impl FixtureShellStatus {
    pub fn new(fixture: FixtureShellData) -> Arc<Self> {
        Arc::new(FixtureShellStatus {
            chat: FixtureStatus::with_state(None),
            fixture,
            shown: Mutex::new(None),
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
        s
    }
}

/// The `<id>` of `/api/workspaces/<id>` (not a sub-route like `/icon`).
fn workspace_id_of(url: &str) -> Option<&str> {
    url.strip_prefix("/api/workspaces/")
        .filter(|id| !id.is_empty() && !id.contains('/') && !id.contains('?'))
}

impl StatusTarget for FixtureShellStatus {
    fn read(&self, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.chat.read(f)
    }

    fn act(&self, f: Act) {
        self.chat.act(f);
    }

    fn changes(&self) -> BoxStream<'static, ()> {
        self.chat.changes()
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
}
