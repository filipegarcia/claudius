//! [`NotificationsData`] from memory, as the server's bus answers: rows
//! per workspace, a version per workspace bumped on every change, the
//! stream's seed (one state per workspace) and its live events (the new
//! row, then the state). For the view tests and the screenshots.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::future::{BoxFuture, FutureExt as _};
use futures::stream::BoxStream;
use serde_json::{Map, Value, json};

use crate::data::{NotificationsData, StreamMsg};
use crate::types::{NotificationRow, is_actionable_kind};

/// A request the fixture got.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    List,
    Counts,
    MarkRead { id: String, workspace: String },
    MarkAll { workspace: String },
    MarkSession { workspace: String, session: String },
    Stream,
}

#[derive(Default)]
struct Inner {
    rows: Vec<NotificationRow>,
    /// Workspace order, and each one's version.
    versions: Vec<(String, f64)>,
    calls: Vec<Call>,
    subscribers: Vec<UnboundedSender<StreamMsg>>,
    list_error: Option<String>,
    now: f64,
}

impl Inner {
    fn version(&mut self, ws: &str) -> f64 {
        match self.versions.iter_mut().find(|(id, _)| id == ws) {
            Some((_, v)) => {
                *v += 1.;
                *v
            }
            None => {
                self.versions.push((ws.to_owned(), 1.));
                1.
            }
        }
    }

    fn state(&self, ws: &str, version: f64) -> Value {
        let unread: Vec<&NotificationRow> = self
            .rows
            .iter()
            .filter(|r| r.workspace_id == ws && r.unread())
            .collect();
        let mut per = BTreeMap::<String, u32>::new();
        for r in &unread {
            if let Some(s) = &r.session_id {
                *per.entry(s.clone()).or_default() += 1;
            }
        }
        json!({
            "workspaceId": ws,
            "version": version,
            "totalUnread": unread.len(),
            "perSession": per,
        })
    }

    fn send(&mut self, msg: &Value) {
        let text = msg.to_string();
        self.subscribers
            .retain(|s| s.unbounded_send(StreamMsg::Message(text.clone())).is_ok());
    }

    /// The bus's state emit for `ws`.
    fn emit_state(&mut self, ws: &str) {
        let v = self.version(ws);
        let mut s = self.state(ws, v);
        s.as_object_mut()
            .unwrap()
            .insert("type".into(), "state".into());
        // `{type, ...state}`: the type first.
        let mut m = Map::new();
        m.insert("type".into(), "state".into());
        for (k, v) in s.as_object().unwrap() {
            if k != "type" {
                m.insert(k.clone(), v.clone());
            }
        }
        self.send(&Value::Object(m));
    }
}

/// The in-memory server (clones share it).
#[derive(Clone, Default)]
pub struct FixtureNotificationsData {
    inner: Arc<Mutex<Inner>>,
}

/// A row for the fixtures: `id`, its workspace and session, kind, title,
/// body, created at.
pub fn row(
    id: &str,
    workspace: &str,
    session: Option<&str>,
    kind: &str,
    title: &str,
    body: Option<&str>,
    created_at: f64,
) -> NotificationRow {
    NotificationRow {
        id: id.into(),
        workspace_id: workspace.into(),
        session_id: session.map(str::to_owned),
        run_id: None,
        job_id: None,
        kind: kind.into(),
        title: title.into(),
        body: body.map(str::to_owned),
        payload: None,
        created_at,
        read_at: None,
    }
}

/// The demo's clock (2026-12-06 12:00 UTC).
pub const DEMO_NOW: f64 = 1_796_558_400_000.;

impl FixtureNotificationsData {
    /// Rows already stored (their workspaces at version 1).
    pub fn new(rows: Vec<NotificationRow>) -> Self {
        let f = FixtureNotificationsData::default();
        {
            let mut i = f.inner.lock().unwrap();
            for r in &rows {
                if !i.versions.iter().any(|(id, _)| id == &r.workspace_id) {
                    i.versions.push((r.workspace_id.clone(), 1.));
                }
            }
            i.rows = rows;
            i.now = DEMO_NOW;
        }
        f
    }

    /// The demo inbox: a pending permission, a long question (its peek
    /// expands), a finished turn, a scheduled run in another workspace.
    pub fn demo() -> Self {
        let m = 60_000.;
        let mut run = row(
            "n4",
            "wks_other",
            None,
            "scheduled_run_finished",
            "Nightly report finished",
            Some("success"),
            DEMO_NOW - 26. * 60. * m,
        );
        run.job_id = Some("job1".into());
        run.run_id = Some("run1".into());
        FixtureNotificationsData::new(vec![
            row(
                "n1",
                "wks_demo",
                Some("s1"),
                "permission_request",
                "Permission needed: Bash",
                Some("rm -rf node_modules && bun install"),
                DEMO_NOW - 3. * m,
            ),
            row(
                "n2",
                "wks_demo",
                Some("s2"),
                "ask_user_question",
                "Claude has a question",
                Some(
                    "Which database should the new reporting service use for the nightly aggregates: Postgres or SQLite?",
                ),
                DEMO_NOW - 12. * m,
            ),
            row(
                "n3",
                "wks_demo",
                Some("s3"),
                "session_idle",
                "Claude finished a turn",
                Some("Refactor the settings page"),
                DEMO_NOW - 2. * 60. * m,
            ),
            run,
        ])
    }

    /// The requests so far.
    pub fn calls(&self) -> Vec<Call> {
        self.inner.lock().unwrap().calls.clone()
    }

    /// The rows held (read and unread).
    pub fn rows(&self) -> Vec<NotificationRow> {
        self.inner.lock().unwrap().rows.clone()
    }

    /// Makes the list fetch fail with `error` (or answer again).
    pub fn fail_list(&self, error: Option<&str>) {
        self.inner.lock().unwrap().list_error = error.map(str::to_owned);
    }

    /// A new row, as the bus records one: stored, then the `notification`
    /// event and the workspace's state on the stream.
    pub fn push(&self, row: NotificationRow) {
        let mut i = self.inner.lock().unwrap();
        let ws = row.workspace_id.clone();
        let mut n = serde_json::to_value(RowJson(&row)).unwrap();
        n = json!({ "type": "notification", "notification": n });
        i.rows.push(row);
        i.send(&n);
        i.emit_state(&ws);
    }

    /// Ends every open stream with an error (a server bounce).
    pub fn drop_streams(&self) {
        let mut i = self.inner.lock().unwrap();
        for s in i.subscribers.drain(..) {
            let _ = s.unbounded_send(StreamMsg::Error);
        }
    }

    /// Open stream connections.
    pub fn streams(&self) -> usize {
        let mut i = self.inner.lock().unwrap();
        i.subscribers.retain(|s| !s.is_closed());
        i.subscribers.len()
    }

    fn mark(&self, ws: &str, call: Call, pick: impl Fn(&NotificationRow) -> bool) {
        let mut i = self.inner.lock().unwrap();
        i.calls.push(call);
        let now = i.now;
        let mut changed = false;
        for r in i
            .rows
            .iter_mut()
            .filter(|r| r.workspace_id == ws && r.unread())
        {
            if pick(r) {
                r.read_at = Some(now);
                changed = true;
            }
        }
        if changed {
            i.emit_state(ws);
        }
    }
}

/// A row's wire JSON (camelCase, the route's key order).
struct RowJson<'a>(&'a NotificationRow);

impl serde::Serialize for RowJson<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let r = self.0;
        json!({
            "id": r.id,
            "workspaceId": r.workspace_id,
            "sessionId": r.session_id,
            "runId": r.run_id,
            "jobId": r.job_id,
            "kind": r.kind,
            "title": r.title,
            "body": r.body,
            "payload": r.payload,
            "createdAt": r.created_at,
            "readAt": r.read_at,
        })
        .serialize(s)
    }
}

impl NotificationsData for FixtureNotificationsData {
    fn list(&self) -> BoxFuture<'static, Result<Vec<NotificationRow>, String>> {
        let mut i = self.inner.lock().unwrap();
        i.calls.push(Call::List);
        let out = match &i.list_error {
            Some(e) => Err(e.clone()),
            None => {
                let mut rows: Vec<NotificationRow> =
                    i.rows.iter().filter(|r| r.unread()).cloned().collect();
                rows.sort_by(|a, b| b.created_at.total_cmp(&a.created_at));
                rows.truncate(50);
                Ok(rows)
            }
        };
        async move { out }.boxed()
    }

    fn counts(&self) -> BoxFuture<'static, Option<Value>> {
        let mut i = self.inner.lock().unwrap();
        i.calls.push(Call::Counts);
        let mut states = Map::new();
        for (ws, v) in i.versions.clone() {
            states.insert(ws.clone(), i.state(&ws, v));
        }
        let body = json!({ "states": states });
        async move { Some(body) }.boxed()
    }

    fn mark_read(&self, id: &str, workspace_id: &str) -> BoxFuture<'static, ()> {
        let call = Call::MarkRead {
            id: id.into(),
            workspace: workspace_id.into(),
        };
        let id = id.to_owned();
        self.mark(workspace_id, call, |r| r.id == id);
        async {}.boxed()
    }

    fn mark_all_read(&self, workspace_id: &str) -> BoxFuture<'static, ()> {
        let call = Call::MarkAll {
            workspace: workspace_id.into(),
        };
        self.mark(workspace_id, call, |_| true);
        async {}.boxed()
    }

    fn mark_session_read(&self, workspace_id: &str, session_id: &str) -> BoxFuture<'static, ()> {
        let call = Call::MarkSession {
            workspace: workspace_id.into(),
            session: session_id.into(),
        };
        let sid = session_id.to_owned();
        // `markReadBySession` leaves the actionable kinds.
        self.mark(workspace_id, call, |r| {
            r.session_id.as_deref() == Some(sid.as_str()) && !is_actionable_kind(&r.kind)
        });
        async {}.boxed()
    }

    fn stream(&self) -> BoxStream<'static, StreamMsg> {
        let (tx, rx) = unbounded();
        let mut i = self.inner.lock().unwrap();
        i.calls.push(Call::Stream);
        let _ = tx.unbounded_send(StreamMsg::Open);
        for (ws, v) in i.versions.clone() {
            let mut m = Map::new();
            m.insert("type".into(), "state".into());
            for (k, val) in i.state(&ws, v).as_object().unwrap() {
                m.insert(k.clone(), val.clone());
            }
            let _ = tx.unbounded_send(StreamMsg::Message(Value::Object(m).to_string()));
        }
        i.subscribers.push(tx);
        rx.boxed()
    }
}
