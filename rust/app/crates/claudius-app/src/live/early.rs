//! What the first view reads, asked for before there is a window (GP24): the
//! workspaces, then the active one's tabs and sessions, then the chat its
//! restored tab rests on. Each answer is for the shell's first read of it;
//! every later one goes to its route. As soon as the view goes elsewhere (a
//! link, another workspace, a chat that runs) the rest is dropped.

use std::sync::{Arc, Mutex, MutexGuard};

use claudius_transport::Request;
use futures::FutureExt as _;
use futures::channel::oneshot::{Receiver, channel};
use serde_json::Value;
use tokio::task::JoinHandle;

use super::{TransportShellData, open_tabs_of, read_workspaces, sessions_of};
use crate::chat::EarlyRead;
use crate::data::{DataFuture, OpenTabs, SessionSummary, WorkspaceList};

type Answer<T> = Receiver<anyhow::Result<T>>;

#[derive(Default)]
struct Slots {
    workspaces: Option<Answer<WorkspaceList>>,
    /// The workspace the rest is of.
    workspace: String,
    tabs: Option<Answer<OpenTabs>>,
    sessions: Option<Answer<Vec<SessionSummary>>>,
    transcript: Option<(String, JoinHandle<Vec<Value>>)>,
}

/// The answers not taken yet.
#[derive(Clone, Default)]
pub(super) struct Early(Arc<Mutex<Slots>>);

fn taken<T: Send + 'static>(answer: Answer<T>) -> DataFuture<T> {
    async move { answer.await.map_err(|e| anyhow::anyhow!("{e}"))? }.boxed()
}

impl Early {
    fn slots(&self) -> MutexGuard<'_, Slots> {
        self.0.lock().expect("early lock")
    }

    pub(super) fn workspaces(&self) -> Option<DataFuture<WorkspaceList>> {
        self.slots().workspaces.take().map(taken)
    }

    pub(super) fn tabs(&self, workspace: &str) -> Option<DataFuture<OpenTabs>> {
        self.of(workspace)?.tabs.take().map(taken)
    }

    pub(super) fn sessions(&self, workspace: &str) -> Option<DataFuture<Vec<SessionSummary>>> {
        self.of(workspace)?.sessions.take().map(taken)
    }

    /// The first chat: `session`'s transcript, if it is the one read.
    pub(super) fn transcript(&self, session: &str) -> Option<EarlyRead> {
        let read = self.slots().transcript.take();
        self.forget();
        let (_, read) = read.filter(|(id, _)| id == session)?;
        Some(async move { read.await.ok() }.boxed())
    }

    fn of(&self, workspace: &str) -> Option<MutexGuard<'_, Slots>> {
        let slots = self.slots();
        if slots.workspace == workspace {
            return Some(slots);
        }
        drop(slots);
        self.forget();
        None
    }

    /// The tabs changed or the view went elsewhere.
    pub(super) fn forget(&self) {
        let mut slots = self.slots();
        if let Some((_, read)) = slots.transcript.take() {
            read.abort();
        }
        (slots.tabs, slots.sessions) = (None, None);
        slots.workspace.clear();
    }
}

impl TransportShellData {
    /// Starts reading what the first view shows. Call it once, before the
    /// window is made.
    pub fn load_early(&self) {
        let (list_tx, list_rx) = channel();
        self.early.slots().workspaces = Some(list_rx);
        let (front, early, counts) = (self.front.clone(), self.early.clone(), self.counts.clone());
        let pages = self.pages.clone();
        self.backend.handle().spawn(async move {
            counts.add(&counts.workspaces);
            let list = read_workspaces(front.fetch(Request::get("/api/workspaces")).await);
            // As `/` resolves: the store's choice, else the first.
            let active = list.as_ref().ok().and_then(|l| {
                let named = |w: &&crate::data::Workspace| l.active_id.as_ref() == Some(&w.id);
                let w = l.workspaces.iter().find(named).or(l.workspaces.first());
                w.map(|w| w.id.clone())
            });
            let Some(id) = active else {
                let _ = list_tx.send(list);
                return;
            };
            let (tabs_tx, tabs_rx) = channel();
            let (sessions_tx, sessions_rx) = channel();
            {
                let mut slots = early.slots();
                slots.workspace = id.clone();
                (slots.tabs, slots.sessions) = (Some(tabs_rx), Some(sessions_rx));
            }
            // Only now: the shell asks for the tabs once it has the list.
            let _ = list_tx.send(list);
            let page = pages.page(&id);
            let (tabs, sessions) = futures::join!(
                open_tabs_of(&page, &id, &counts),
                sessions_of(&front, &id, &counts)
            );
            if let Some(session) = rests_on(&tabs, &sessions) {
                let mut slots = early.slots();
                // Else the view went elsewhere.
                if slots.workspace == id {
                    let read = tokio::spawn({
                        let session = session.clone();
                        async move { crate::chat::read_transcript(&page, &session).await }
                    });
                    slots.transcript = Some((session, read));
                }
            }
            let _ = tabs_tx.send(tabs);
            let _ = sessions_tx.send(sessions);
        });
    }
}

/// The tab the first chat rests on ([`crate::state::ShellState::restored_tab`]):
/// the saved active one, unless the server holds it.
fn rests_on(
    tabs: &anyhow::Result<OpenTabs>,
    sessions: &anyhow::Result<Vec<SessionSummary>>,
) -> Option<String> {
    let id = tabs
        .as_ref()
        .ok()?
        .active_id
        .as_ref()
        .filter(|a| !a.is_empty())?;
    let held = sessions
        .iter()
        .flatten()
        .any(|s| s.id == *id && s.status.is_some());
    (!held).then(|| id.clone())
}
