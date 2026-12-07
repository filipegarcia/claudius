//! [`FixtureWorkspacePageData`]: the page's data from memory, for the
//! screenshots and the view tests. The workspace requests are U24's
//! [`FixtureWorkspacesData`] (its folders, its workspaces, its log); the
//! move and the mark-read calls are answered here, as the routes do, and
//! logged. Over a store that holds the sessions (the shell's fixture, U25b)
//! the move relocates them as the route does
//! ([`FixtureWorkspacesData::relocate`]).

use std::sync::{Arc, Mutex};

use claudius_workspaces_ui::WorkspacesData;
use claudius_workspaces_ui::fixture::{FixtureWorkspacesData, sample_workspace};
use claudius_workspaces_ui::move_sessions::PreviewCounts;
use futures::future::{BoxFuture, FutureExt as _, ready};
use serde_json::{Value, json};

use crate::data::WorkspacePageData;
use crate::page::MoveReply;

/// The demo workspace's id.
pub const DEMO_ID: &str = "wks_00000000c1a0";

#[derive(Debug, Default)]
struct State {
    log: Vec<(String, Value)>,
    /// The next move's answer, instead of a clean move.
    move_answer: Option<MoveReply>,
}

/// See the module docs.
#[derive(Clone)]
pub struct FixtureWorkspacePageData {
    pub ws: FixtureWorkspacesData,
    state: Arc<Mutex<State>>,
}

impl FixtureWorkspacePageData {
    pub fn new(ws: FixtureWorkspacesData) -> Self {
        FixtureWorkspacePageData {
            ws,
            state: Arc::default(),
        }
    }

    /// The demo: U24's demo folders and one workspace, "Claudius" on
    /// `/Users/demo/projects/claudius`, with a model, a mode, a commit
    /// prefix and the session-error notifications on; its root has 3
    /// sessions.
    pub fn demo() -> Self {
        let ws = FixtureWorkspacesData::demo();
        ws.add_workspace(demo_workspace());
        ws.set_preview(Some(PreviewCounts {
            count: Some(3),
            busy: 0,
            shared_with: Vec::new(),
        }));
        FixtureWorkspacePageData::new(ws)
    }

    /// The next move answers this.
    pub fn set_move_answer(&self, reply: Option<MoveReply>) {
        self.state.lock().unwrap().move_answer = reply;
    }

    /// The page's own requests so far: `"<METHOD> <url>"` and the body.
    pub fn log(&self) -> Vec<(String, Value)> {
        self.state.lock().unwrap().log.clone()
    }

    /// The workspace `id` as the store holds it now.
    pub fn workspace(&self, id: &str) -> Option<Value> {
        self.ws
            .workspaces()
            .into_iter()
            .find(|w| w.get("id").and_then(Value::as_str) == Some(id))
    }
}

/// The demo's store entry.
pub fn demo_workspace() -> Value {
    let mut w = sample_workspace(
        DEMO_ID,
        "Claudius",
        "/Users/demo/projects/claudius",
        "#5588dd",
    );
    w["defaults"] = json!({
        "model": "claude-opus-4-7",
        "permissionMode": "acceptEdits",
        "notifications": {
            "enabled": true,
            "onClick": "jump",
            "enabledKinds": [
                "permission_request", "ask_user_question", "plan_approval_request",
                "session_idle", "scheduled_run_finished", "session_error"
            ]
        }
    });
    w["commitPrefix"] = json!({
        "enabled": true,
        "branchPattern": "{type}/{id}-{rest}",
        "template": "{type} #{id} - "
    });
    w
}

impl WorkspacePageData for FixtureWorkspacePageData {
    fn workspaces(&self) -> Arc<dyn WorkspacesData> {
        Arc::new(self.ws.clone())
    }

    fn move_sessions(&self, id: &str, to: &str) -> BoxFuture<'static, MoveReply> {
        let url = format!("POST /api/workspaces/{id}/move-sessions");
        let mut s = self.state.lock().unwrap();
        s.log.push((url, json!({ "to": to })));
        if let Some(r) = s.move_answer.take() {
            return ready(r).boxed();
        }
        drop(s);
        // Over a store that holds the sessions (the shell's fixture, U25b),
        // as the route moves them.
        match self.ws.relocate(id, to) {
            Some(Ok(moved)) => {
                return ready(MoveReply::Answered {
                    ok: true,
                    status: 200,
                    body: json!({ "moved": moved, "failed": [] }),
                })
                .boxed();
            }
            Some(Err((status, error))) => {
                return ready(MoveReply::Answered {
                    ok: false,
                    status,
                    body: json!({ "error": error }),
                })
                .boxed();
            }
            None => {}
        }
        let ws = self.ws.clone();
        let (id, to) = (id.to_owned(), to.to_owned());
        async move {
            ws.update(&id, json!({ "rootPath": to })).await;
            MoveReply::Answered {
                ok: true,
                status: 200,
                body: json!({ "moved": 3, "failed": [] }),
            }
        }
        .boxed()
    }

    fn read_by_kind(&self, workspace_id: &str, kind: &str) -> BoxFuture<'static, ()> {
        self.state.lock().unwrap().log.push((
            "POST /api/notifications/read-by-kind".into(),
            json!({ "workspaceId": workspace_id, "kind": kind }),
        ));
        ready(()).boxed()
    }
}
