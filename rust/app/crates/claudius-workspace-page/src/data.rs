//! What the page reads and writes, as the [`WorkspacePageData`] trait.
//! The requests U24's dialogs already make go through its
//! [`WorkspacesData`]; this adds the page's own two:
//!
//! | Method | Request | TS |
//! |---|---|---|
//! | [`WorkspacesData::update`] | `PATCH /api/workspaces/<id>` | `update` (page.tsx:277) |
//! | [`WorkspacesData::remove`] | `DELETE /api/workspaces/<id>` | `remove` (page.tsx:322) |
//! | [`WorkspacesData::upload_icon`] | `POST /api/workspaces/<id>/icon`, then `PATCH` | `uploadIcon` (page.tsx:298) |
//! | [`WorkspacesData::move_preview`] | `GET /api/workspaces/<id>/move-sessions` | page.tsx:189 |
//! | [`WorkspacesData::list_dirs`] / [`WorkspacesData::create_dir`] | `/api/fs/dirs` | the `DirectoryPicker` |
//! | [`WorkspacePageData::move_sessions`] | `POST /api/workspaces/<id>/move-sessions` | page.tsx:206 |
//! | [`WorkspacePageData::read_by_kind`] | `POST /api/notifications/read-by-kind` | page.tsx:288 |
//!
//! [`TransportWorkspacePageData`] sends them through a [`Transport`];
//! [`crate::fixture::FixtureWorkspacePageData`] answers from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_transport::{Request, Response, Transport};
use claudius_workspaces_ui::data::{rejection_message, res_json};
use claudius_workspaces_ui::{TransportWorkspacesData, WorkspacesData};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value, json};

use crate::page::MoveReply;

/// The page's requests (see the module docs).
pub trait WorkspacePageData: Send + Sync + 'static {
    /// The workspace requests shared with U24's dialogs.
    fn workspaces(&self) -> Arc<dyn WorkspacesData>;
    /// `POST /api/workspaces/<id>/move-sessions` `{to}`.
    fn move_sessions(&self, id: &str, to: &str) -> BoxFuture<'static, MoveReply>;
    /// `POST /api/notifications/read-by-kind` `{workspaceId, kind}` (its
    /// answer is ignored: best effort).
    fn read_by_kind(&self, workspace_id: &str, kind: &str) -> BoxFuture<'static, ()>;
}

/// Every request the page itself sends, for the transport and the tests.
pub mod request {
    use super::*;

    fn json_req(url: String, body: &Value) -> Request {
        Request::new("POST", url)
            .header("Content-Type", "application/json")
            .body(js::stringify(body))
    }

    pub fn move_sessions(id: &str, to: &str) -> Request {
        json_req(
            format!("/api/workspaces/{id}/move-sessions"),
            &json!({ "to": to }),
        )
    }

    pub fn read_by_kind(workspace_id: &str, kind: &str) -> Request {
        json_req(
            "/api/notifications/read-by-kind".into(),
            &json!({ "workspaceId": workspace_id, "kind": kind }),
        )
    }
}

/// The move's read (page.tsx:211-215): `res.ok`, the status and
/// `await res.json().catch(() => ({}))`.
pub fn read_move(res: &Response) -> MoveReply {
    MoveReply::Answered {
        ok: res.ok(),
        status: res.status,
        body: res_json(res).unwrap_or_else(|_| Value::Object(Map::new())),
    }
}

/// [`WorkspacePageData`] over a [`Transport`], its futures run on the
/// engine's runtime.
pub struct TransportWorkspacePageData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
    workspaces: Arc<dyn WorkspacesData>,
}

impl TransportWorkspacePageData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportWorkspacePageData {
            workspaces: Arc::new(TransportWorkspacesData::new(transport.clone(), rt.clone())),
            transport,
            rt,
        }
    }

    fn send(&self, req: Request) -> BoxFuture<'static, Result<Response, String>> {
        let t = self.transport.clone();
        let task = self.rt.spawn(async move {
            t.fetch(req)
                .await
                .map_err(|e| rejection_message(e.page_text()))
        });
        async move { task.await.map_err(|e| e.to_string())? }.boxed()
    }
}

impl WorkspacePageData for TransportWorkspacePageData {
    fn workspaces(&self) -> Arc<dyn WorkspacesData> {
        self.workspaces.clone()
    }

    fn move_sessions(&self, id: &str, to: &str) -> BoxFuture<'static, MoveReply> {
        let res = self.send(request::move_sessions(id, to));
        async move {
            match res.await {
                Ok(r) => read_move(&r),
                Err(_) => MoveReply::Rejected,
            }
        }
        .boxed()
    }

    fn read_by_kind(&self, workspace_id: &str, kind: &str) -> BoxFuture<'static, ()> {
        let res = self.send(request::read_by_kind(workspace_id, kind));
        async move {
            let _ = res.await;
        }
        .boxed()
    }
}
