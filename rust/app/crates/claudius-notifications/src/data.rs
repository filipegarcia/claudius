//! What the provider and the drawer read and send, as the
//! [`NotificationsData`] trait:
//!
//! | Method | Request | TS |
//! |---|---|---|
//! | [`NotificationsData::list`] | `GET /api/notifications?workspace=all&limit=50&unreadOnly=1` | `useNotificationCenter` |
//! | [`NotificationsData::counts`] | `GET /api/notifications/counts` | the provider's boot / recovery fetch |
//! | [`NotificationsData::mark_read`] | `POST /api/notifications/<id>/read` `{workspaceId}` | `markRead`, the auto-read |
//! | [`NotificationsData::mark_all_read`] | `POST /api/notifications/read-all` `{workspaceId}` | `markAllRead` |
//! | [`NotificationsData::mark_session_read`] | `POST /api/notifications/read-by-session` `{workspaceId, sessionId}` | `markSessionRead` |
//! | [`NotificationsData::stream`] | `EventSource('/api/notifications/stream')` | the provider's live stream |
//!
//! The marks' answers are ignored (the next state event reconciles), as are
//! their failures. `read-by-kind` is the Workspace page's (U25).

use std::sync::Arc;

use claudius_agent::js;
use claudius_transport::{
    EventSourceEvent, Request, Response, Transport, TransportError, spawn_read,
};
use futures::StreamExt as _;
use futures::future::{BoxFuture, FutureExt as _};
use futures::stream::BoxStream;
use serde_json::{Value, json};

use crate::center::LIST_URL;
use crate::types::{NotificationRow, rows_of};

/// `/api/notifications/counts`.
pub const COUNTS_URL: &str = "/api/notifications/counts";
/// `/api/notifications/stream`.
pub const STREAM_URL: &str = "/api/notifications/stream";

/// One stream connection's events, as the provider handles them.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamMsg {
    /// `onopen`: the backoff starts over.
    Open,
    /// `onmessage`'s `ev.data` (the default event type only).
    Message(String),
    /// `onerror`: the connection is closed; the provider refetches the
    /// counts and reopens after the backoff.
    Error,
}

/// The provider's and the drawer's requests (see the module docs).
pub trait NotificationsData: Send + Sync + 'static {
    /// The drawer's list, or the hook's `error` (`HTTP <status>`, the
    /// rejection's message, `JSON.parse`'s).
    fn list(&self) -> BoxFuture<'static, Result<Vec<NotificationRow>, String>>;
    /// The counts answer's body; none for a non-ok answer or any failure
    /// (best effort).
    fn counts(&self) -> BoxFuture<'static, Option<Value>>;
    fn mark_read(&self, id: &str, workspace_id: &str) -> BoxFuture<'static, ()>;
    fn mark_all_read(&self, workspace_id: &str) -> BoxFuture<'static, ()>;
    fn mark_session_read(&self, workspace_id: &str, session_id: &str) -> BoxFuture<'static, ()>;
    /// One connection of the stream: its events until it errors (then it
    /// ends). Dropping it closes the connection.
    fn stream(&self) -> BoxStream<'static, StreamMsg>;
}

/// Every request the trait's methods send.
pub mod request {
    use super::*;

    pub fn list() -> Request {
        Request::get(LIST_URL)
    }
    pub fn counts() -> Request {
        Request::get(COUNTS_URL)
    }
    /// `/api/notifications/${id}/read` (the id as is, as the template
    /// literal puts it).
    pub fn mark_read(id: &str, workspace_id: &str) -> Request {
        Request::post(format!("/api/notifications/{id}/read"))
            .json(json!({ "workspaceId": workspace_id }).to_string())
    }
    pub fn mark_all_read(workspace_id: &str) -> Request {
        Request::post("/api/notifications/read-all")
            .json(json!({ "workspaceId": workspace_id }).to_string())
    }
    pub fn mark_session_read(workspace_id: &str, session_id: &str) -> Request {
        Request::post("/api/notifications/read-by-session")
            .json(json!({ "workspaceId": workspace_id, "sessionId": session_id }).to_string())
    }
}

/// `err.message` of a rejected fetch.
pub fn rejection_message(e: &TransportError) -> String {
    let text = e.page_text();
    text.strip_prefix("TypeError: ").unwrap_or(text).to_owned()
}

fn parse_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    js::json_parse(text.strip_prefix('\u{feff}').unwrap_or(&text))
}

/// The hook's read: `if (!res.ok) throw new Error(\`HTTP ${res.status}\`)`,
/// then `data.items ?? []`.
pub fn read_list(res: &Response) -> Result<Vec<NotificationRow>, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    Ok(rows_of(&parse_json(res)?))
}

/// The provider's read: `if (!res.ok) return null`; a body that doesn't
/// parse is the `catch`'s nothing.
pub fn read_counts(res: &Response) -> Option<Value> {
    if !res.ok() {
        return None;
    }
    parse_json(res).ok()
}

/// [`NotificationsData`] through a [`Transport`]. The futures and the
/// stream's connection run on `rt` (the engine's runtime); the caller may
/// poll them anywhere.
pub struct TransportNotificationsData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportNotificationsData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportNotificationsData { transport, rt }
    }

    fn send<T: Send + 'static>(
        &self,
        req: Request,
        read: impl FnOnce(Result<Response, TransportError>) -> T + Send + 'static,
    ) -> BoxFuture<'static, Option<T>> {
        let t = self.transport.clone();
        let task = self.rt.spawn(async move { read(t.fetch(req).await) });
        async move { task.await.ok() }.boxed()
    }

    fn fire(&self, req: Request) -> BoxFuture<'static, ()> {
        let fut = self.send(req, |_| ());
        async move {
            fut.await;
        }
        .boxed()
    }
}

impl NotificationsData for TransportNotificationsData {
    fn list(&self) -> BoxFuture<'static, Result<Vec<NotificationRow>, String>> {
        let fut = self.send(request::list(), |r| match r {
            Ok(res) => read_list(&res),
            Err(e) => Err(rejection_message(&e)),
        });
        async move { fut.await.unwrap_or_else(|| Err("aborted".into())) }.boxed()
    }

    fn counts(&self) -> BoxFuture<'static, Option<Value>> {
        // Dropped once a newer one is asked for, which ends the request.
        let t = self.transport.clone();
        let read = spawn_read(&self.rt, async move {
            let res = t.fetch(request::counts()).await.ok()?;
            read_counts(&res)
        });
        async move { read.await.ok().flatten() }.boxed()
    }

    fn mark_read(&self, id: &str, workspace_id: &str) -> BoxFuture<'static, ()> {
        self.fire(request::mark_read(id, workspace_id))
    }

    fn mark_all_read(&self, workspace_id: &str) -> BoxFuture<'static, ()> {
        self.fire(request::mark_all_read(workspace_id))
    }

    fn mark_session_read(&self, workspace_id: &str, session_id: &str) -> BoxFuture<'static, ()> {
        self.fire(request::mark_session_read(workspace_id, session_id))
    }

    fn stream(&self) -> BoxStream<'static, StreamMsg> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let t = self.transport.clone();
        self.rt.spawn(async move {
            let mut es = t.event_source(STREAM_URL);
            loop {
                // Dropping the stream closes the connection at once (an
                // idle stream sends no events to notice it by).
                let ev = tokio::select! {
                    ev = es.recv() => ev,
                    _ = tx.closed() => None,
                };
                let Some(ev) = ev else { break };
                let msg = match ev {
                    EventSourceEvent::Open => StreamMsg::Open,
                    EventSourceEvent::Message {
                        data, event_type, ..
                    } if event_type == "message" => StreamMsg::Message(data),
                    EventSourceEvent::Message { .. } => continue,
                    EventSourceEvent::Error { .. } => {
                        let _ = tx.send(StreamMsg::Error);
                        break;
                    }
                };
                if tx.send(msg).is_err() {
                    break;
                }
            }
            es.close();
        });
        futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|m| (m, rx)) })
            .boxed()
    }
}
