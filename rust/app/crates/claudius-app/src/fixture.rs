//! [`FixtureShellData`]: the [`ShellData`] of a JSON file holding what the
//! routes answer, for running the shell without a server (U04b puts the
//! transport behind the same trait).
//!
//! ```json
//! {
//!   "workspaces": { "workspaces": [ … ], "activeId": "wks_…" },
//!   "openTabs": { "wks_…": { "tabs": [ … ], "activeId": …, "labelMaxWidth": 180, "titles": { … }, "pinned": [ … ] } },
//!   "sessions": [ { "id": …, "cwd": …, "title": …, "createdAt": …, "status": "running" } ],
//!   "activeSession": { "wks_…": { "ready": true, "pending": false, "hasError": false } }
//! }
//! ```
//!
//! `workspaces` is `GET /api/workspaces`, each `openTabs` entry is `GET
//! /api/sessions/open-tabs` with that workspace active (a workspace with no
//! entry answers the route's defaults), `sessions` is `GET /api/sessions`
//! (filtered per workspace by `cwd`, as `?workspaceId=` does), and
//! `activeSession` is the optional bound-session state the chat would hold.
//! Writes change the in-memory copy and notify subscribers; the file is
//! never written.
//!
//! Over the fixture, U24's workspace dialogs and U25's Workspace page write
//! these same workspaces (U25b): [`FixtureShellData::workspaces_data`] hands
//! them a `FixtureWorkspacesData` whose store is this fixture (its
//! [`WorkspaceStore`] impl), so a create, an edit, a move, a reorder or a
//! delete lands here and the rail, the page and the switcher follow, as
//! they do over the engine.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use claudius_workspaces_ui::fixture::{FixtureWorkspacesData, WorkspaceStore};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::future::{self, FutureExt as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::data::{
    ActiveSessionState, DataFuture, IconImage, LiveStatus, OpenTabs, OpenTabsPut, SessionSummary,
    ShellChange, ShellData, Workspace, WorkspaceList,
};

/// The fixture file's shape.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fixture {
    pub workspaces: WorkspaceList,
    #[serde(default)]
    pub open_tabs: BTreeMap<String, OpenTabs>,
    #[serde(default)]
    pub sessions: Vec<SessionSummary>,
    #[serde(default)]
    pub active_session: BTreeMap<String, ActiveSessionState>,
}

/// The bundled fixture: 3 workspaces, 10 tabs, every tab status.
pub const BUILTIN: &str = include_str!("../fixtures/shell.json");

struct State {
    fixture: Fixture,
    created: u64,
    /// Epoch ms a created session gets.
    now_ms: f64,
    /// Workspace writes so far (each one's `Date.now()` is a second later).
    edits: u64,
    /// The uploaded icons, by workspace id.
    icons: BTreeMap<String, Vec<u8>>,
    /// Saving a strip fails.
    tab_saves_fail: bool,
    /// Initial drafts passed to `create_session_with_draft`, by session id.
    initial_drafts: BTreeMap<String, String>,
    /// How often the workspace list was read.
    workspace_reads: usize,
}

/// Clones share the data (and its subscribers).
#[derive(Clone)]
pub struct FixtureShellData {
    state: Arc<Mutex<State>>,
    subscribers: Arc<Mutex<Vec<UnboundedSender<ShellChange>>>>,
}

impl FixtureShellData {
    pub fn new(fixture: Fixture) -> Self {
        FixtureShellData {
            state: Arc::new(Mutex::new(State {
                fixture,
                created: 0,
                now_ms: 1_795_723_200_000.,
                edits: 0,
                icons: BTreeMap::new(),
                tab_saves_fail: false,
                initial_drafts: BTreeMap::new(),
                workspace_reads: 0,
            })),
            subscribers: Arc::default(),
        }
    }

    pub fn from_json(text: &str) -> anyhow::Result<Self> {
        Ok(Self::new(serde_json::from_str(text)?))
    }

    /// How often the workspace list was read.
    pub fn workspace_reads(&self) -> usize {
        self.state.lock().expect("fixture lock").workspace_reads
    }

    /// The `initialDraftText` passed when `session_id` was created, if any.
    pub fn initial_draft(&self, session_id: &str) -> Option<String> {
        self.state
            .lock()
            .expect("fixture lock")
            .initial_drafts
            .get(session_id)
            .cloned()
    }

    pub fn from_path(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading the fixture {}", path.display()))?;
        Self::from_json(&text).with_context(|| format!("parsing the fixture {}", path.display()))
    }

    /// [`BUILTIN`].
    pub fn builtin() -> Self {
        Self::from_json(BUILTIN).expect("the bundled fixture parses")
    }

    /// The current data (what a reload would read).
    pub fn snapshot(&self) -> Fixture {
        self.state.lock().expect("fixture lock").fixture.clone()
    }

    /// One workspace by id (what `GET /api/workspaces/<id>` reads).
    pub fn workspace(&self, id: &str) -> Option<Workspace> {
        self.state
            .lock()
            .expect("fixture lock")
            .fixture
            .workspaces
            .workspaces
            .iter()
            .find(|w| w.id == id)
            .cloned()
    }

    /// Changes the data and notifies, as a server-side change would (a
    /// session finishing its turn, a rename in another window).
    pub fn change(&self, change: ShellChange, f: impl FnOnce(&mut Fixture)) {
        f(&mut self.state.lock().expect("fixture lock").fixture);
        self.notify(change);
    }

    /// `PUT /api/sessions/open-tabs` fails from now on, or no longer.
    pub fn fail_tab_saves(&self, fail: bool) {
        self.state.lock().expect("fixture lock").tab_saves_fail = fail;
    }

    fn notify(&self, change: ShellChange) {
        self.subscribers
            .lock()
            .expect("subscribers lock")
            .retain(|tx| tx.unbounded_send(change.clone()).is_ok());
    }

    fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Fixture) -> anyhow::Result<T>,
    ) -> DataFuture<T> {
        let out = f(&self.state.lock().expect("fixture lock").fixture);
        future::ready(out).boxed()
    }

    /// Sets or takes away the icon file of `id`, its workspace unchanged.
    pub fn set_icon_file(&self, id: &str, bytes: Option<Vec<u8>>) {
        let icons = &mut self.state.lock().expect("fixture lock").icons;
        match bytes {
            Some(bytes) => icons.insert(id.to_owned(), bytes),
            None => icons.remove(id),
        };
    }

    /// U24's dialogs' and U25's page's data over these workspaces (U25b):
    /// the demo folders, each workspace's root among them, and this fixture
    /// as the store (one list: see the module docs).
    pub fn workspaces_data(&self) -> FixtureWorkspacesData {
        let data = FixtureWorkspacesData::demo().with_store(Arc::new(self.clone()));
        for w in &self.snapshot().workspaces.workspaces {
            data.add_dir(&w.root_path);
        }
        data
    }

    fn root_of(fixture: &Fixture, workspace_id: &str) -> anyhow::Result<String> {
        fixture
            .workspaces
            .workspaces
            .iter()
            .find(|w| w.id == workspace_id)
            .map(|w| w.root_path.clone())
            .ok_or_else(|| anyhow::anyhow!("workspace not found"))
    }
}

impl ShellData for FixtureShellData {
    fn workspaces(&self) -> DataFuture<WorkspaceList> {
        self.state.lock().expect("fixture lock").workspace_reads += 1;
        self.read(|f| Ok(f.workspaces.clone()))
    }

    fn select_workspace(&self, id: &str) -> DataFuture<()> {
        let id = id.to_owned();
        let found = {
            let mut s = self.state.lock().expect("fixture lock");
            let found = s.fixture.workspaces.workspaces.iter().any(|w| w.id == id);
            if found {
                s.fixture.workspaces.active_id = Some(id);
            }
            found
        };
        if !found {
            return future::ready(Err(anyhow::anyhow!("workspace not found"))).boxed();
        }
        self.notify(ShellChange::Workspaces);
        future::ready(Ok(())).boxed()
    }

    fn workspace_status(&self, id: &str) -> DataFuture<u16> {
        // `getWorkspace(id)`, else the route's 404.
        let status = if self.workspace(id).is_some() {
            200
        } else {
            404
        };
        future::ready(Ok(status)).boxed()
    }

    fn open_tabs(&self, workspace_id: &str) -> DataFuture<OpenTabs> {
        let id = workspace_id.to_owned();
        self.read(move |f| Ok(f.open_tabs.get(&id).cloned().unwrap_or_default()))
    }

    fn put_open_tabs(&self, workspace_id: &str, body: OpenTabsPut) -> DataFuture<()> {
        {
            let mut s = self.state.lock().expect("fixture lock");
            if s.tab_saves_fail {
                return future::ready(Err(anyhow::anyhow!("HTTP 503"))).boxed();
            }
            let entry = s
                .fixture
                .open_tabs
                .entry(workspace_id.to_owned())
                .or_default();
            if let Some(tabs) = body.tabs {
                entry.tabs = tabs;
            }
            if let Some(active) = body.active_id {
                entry.active_id = active;
            }
            if let Some(pinned) = body.pinned {
                entry.pinned = pinned;
            }
            if let Some(w) = body.label_max_width {
                entry.label_max_width = w;
            }
        }
        self.notify(ShellChange::OpenTabs {
            workspace_id: workspace_id.to_owned(),
        });
        future::ready(Ok(())).boxed()
    }

    fn sessions(&self, workspace_id: &str) -> DataFuture<Vec<SessionSummary>> {
        let id = workspace_id.to_owned();
        self.read(move |f| {
            // `?workspaceId=` of an unknown workspace lists every session.
            let root = Self::root_of(f, &id).ok();
            Ok(f.sessions
                .iter()
                .filter(|s| root.as_ref().is_none_or(|r| *r == s.cwd))
                .cloned()
                .collect())
        })
    }

    fn create_session(&self, workspace_id: &str) -> DataFuture<String> {
        self.create_session_with_draft(workspace_id, "")
    }

    fn create_session_with_draft(&self, workspace_id: &str, draft: &str) -> DataFuture<String> {
        let made = {
            let mut s = self.state.lock().expect("fixture lock");
            Self::root_of(&s.fixture, workspace_id).map(|cwd| {
                s.created += 1;
                let id = format!("5e55f1c7-0000-4000-8000-{:012x}", s.created);
                let created_at = s.now_ms + s.created as f64 * 1000.;
                s.fixture.sessions.push(SessionSummary {
                    id: id.clone(),
                    cwd,
                    workspace_root: None,
                    model: None,
                    title: None,
                    created_at,
                    status: Some(LiveStatus::Idle),
                    account_id: None,
                    account_label: None,
                });
                if !draft.is_empty() {
                    s.initial_drafts.insert(id.clone(), draft.to_owned());
                }
                id
            })
        };
        if made.is_ok() {
            self.notify(ShellChange::Sessions {
                workspace_id: workspace_id.to_owned(),
            });
        }
        future::ready(made).boxed()
    }

    fn workspace_icon(&self, id: &str) -> DataFuture<Option<IconImage>> {
        let id = id.to_owned();
        let bytes = self
            .state
            .lock()
            .expect("fixture lock")
            .icons
            .get(&id)
            .cloned();
        // Only an image icon serves its file (the route 404s otherwise).
        self.read(move |f| {
            let image =
                f.workspaces.workspaces.iter().any(|w| {
                    w.id == id && w.icon.get("kind").and_then(Value::as_str) == Some("image")
                });
            Ok(bytes.filter(|_| image).map(|bytes| IconImage {
                bytes,
                content_type: "image/png".into(),
            }))
        })
    }

    fn active_session_state(&self, workspace_id: &str) -> Option<ActiveSessionState> {
        self.state
            .lock()
            .expect("fixture lock")
            .fixture
            .active_session
            .get(workspace_id)
            .copied()
    }

    fn subscribe(&self) -> UnboundedReceiver<ShellChange> {
        let (tx, rx) = unbounded();
        self.subscribers.lock().expect("subscribers lock").push(tx);
        rx
    }
}

/// The workspace store the dialogs and the page write (U25b), as
/// `workspaces-store.ts` keeps it: a created entry gets `createdAt`,
/// `updatedAt` and `lastOpenedAt` (`createWorkspace`), a changed one a new
/// `updatedAt` (`updateWorkspace`), a reorder none; deleting the active
/// workspace makes the first one active (`deleteWorkspace`). Every write
/// tells the shell ([`ShellChange::Workspaces`]).
impl WorkspaceStore for FixtureShellData {
    fn workspaces(&self) -> Vec<Value> {
        let s = self.state.lock().expect("fixture lock");
        s.fixture
            .workspaces
            .workspaces
            .iter()
            .filter_map(|w| serde_json::to_value(w).ok())
            .collect()
    }

    fn edit(&self, f: &mut dyn FnMut(&mut Vec<Value>)) {
        let before = WorkspaceStore::workspaces(self);
        let mut list = before.clone();
        f(&mut list);
        if list == before {
            return;
        }
        {
            let mut s = self.state.lock().expect("fixture lock");
            s.edits += 1;
            let now = s.now_ms + s.edits as f64 * 1000.;
            let next: Vec<Workspace> = list
                .into_iter()
                .filter_map(|mut v| {
                    let id = v.get("id").and_then(Value::as_str).map(str::to_owned);
                    match before
                        .iter()
                        .find(|b| b.get("id").and_then(Value::as_str) == id.as_deref())
                    {
                        None => {
                            v["createdAt"] = now.into();
                            v["updatedAt"] = now.into();
                            v["lastOpenedAt"] = now.into();
                        }
                        Some(old) if *old != v => v["updatedAt"] = now.into(),
                        Some(_) => {}
                    }
                    // An entry the store's shape refuses (a non-string
                    // name) stays as it was; a new one isn't listed.
                    serde_json::from_value(v).ok().or_else(|| {
                        let old = &s.fixture.workspaces.workspaces;
                        old.iter().find(|w| Some(&w.id) == id.as_ref()).cloned()
                    })
                })
                .collect();
            let list = &mut s.fixture.workspaces;
            if list
                .active_id
                .as_ref()
                .is_some_and(|a| !next.iter().any(|w| &w.id == a))
            {
                list.active_id = next.first().map(|w| w.id.clone());
            }
            list.workspaces = next;
        }
        self.notify(ShellChange::Workspaces);
    }

    fn sessions_under(&self, root: &str) -> Option<(u64, u64)> {
        let s = self.state.lock().expect("fixture lock");
        let under: Vec<&SessionSummary> = s
            .fixture
            .sessions
            .iter()
            .filter(|x| x.cwd == root)
            .collect();
        let busy = under
            .iter()
            .filter(|x| x.status.is_some_and(|st| st != LiveStatus::Idle))
            .count();
        Some((under.len() as u64, busy as u64))
    }

    fn move_sessions(&self, from: &str, to: &str) -> Option<u64> {
        let (moved, touched) = {
            let mut s = self.state.lock().expect("fixture lock");
            let mut moved = 0;
            for x in s.fixture.sessions.iter_mut().filter(|x| x.cwd == from) {
                x.cwd = to.to_owned();
                moved += 1;
            }
            let touched: Vec<String> = s
                .fixture
                .workspaces
                .workspaces
                .iter()
                .filter(|w| w.root_path == from || w.root_path == to)
                .map(|w| w.id.clone())
                .collect();
            (moved, touched)
        };
        for workspace_id in touched {
            self.notify(ShellChange::Sessions { workspace_id });
        }
        Some(moved)
    }

    /// The file, and a new `updatedAt` (the tile's image is keyed on it, so
    /// a second upload redraws).
    fn set_icon(&self, id: &str, bytes: &[u8]) {
        {
            let mut s = self.state.lock().expect("fixture lock");
            s.icons.insert(id.to_owned(), bytes.to_vec());
            s.edits += 1;
            let now = s.now_ms + s.edits as f64 * 1000.;
            if let Some(w) = s
                .fixture
                .workspaces
                .workspaces
                .iter_mut()
                .find(|w| w.id == id)
            {
                w.updated_at = now;
            }
        }
        self.notify(ShellChange::Workspaces);
    }
}
