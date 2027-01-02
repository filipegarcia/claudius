//! [`TransportShellData`]: the [`ShellData`] of a running engine, through
//! the routes the React shell calls, over a [`Backend`]'s transports.
//!
//! | Method | Request |
//! |---|---|
//! | `workspaces` | `GET /api/workspaces` |
//! | `select_workspace` | `POST /api/workspaces/<id>/select` |
//! | `workspace_status` | `GET /api/workspaces/<id>` |
//! | `open_tabs` / `put_open_tabs` | `GET` / `PUT /api/sessions/open-tabs` |
//! | `sessions` | `GET /api/sessions?workspaceId=<id>` |
//! | `create_session` | `POST /api/sessions` with `{}` |
//! | `workspace_icon` | `GET /api/workspaces/<id>/icon` |
//! | `customizations` | `GET /api/customizations` |
//! | `open_resting_chat` | `GET /api/sessions/transcript/<id>` (U23; the chat's own once woken) |
//!
//! **Cookies.** The open-tabs routes and a cwd-less `POST /api/sessions`
//! scope to the `claudius.workspace` cookie, which the front door sets when
//! a page under `/<workspace id>` loads (`proxy.ts`). So each workspace is
//! its own "page" here, with its own cookie jar holding that cookie: its
//! strip reads and writes, its new sessions and its chat ([`LiveChat`]) all
//! go through it, and no two workspaces share one. The front door's jar
//! (the workspace list, `select`) holds what `select` sets.
//!
//! **Change notifications**, as the React app refreshes:
//! - [`ShellChange::Workspaces`] after a `select` (the store's active
//!   workspace moved; the React app reloads the page then). The shell also
//!   re-reads the list when its window comes to the front, as
//!   `useWorkspaces` does on `focus` / `visibilitychange`.
//! - [`ShellChange::Sessions`] after `create_session`, and whenever a
//!   workspace's chat re-read its session list (`refreshSessions`: after a
//!   switch or a create, on each turn's `result`, on `visibilitychange`, and
//!   by the hook's 30 s poll while anything runs). That is what moves the
//!   React strip's dots for the tabs the chat isn't bound to: the shell
//!   then takes the chat's merged list itself (`session.sessions`, U04e)
//!   for that workspace, and fetches only the others'. The bound tab's dot
//!   reads the chat's own state, which its stream keeps live.
//! - [`ShellChange::OpenTabs`] after a `PUT`.
//!
//! The server pushes nothing else the shell reads: the notifications
//! stream carries unread counts (U15).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use claudius_core::js_string;
use claudius_transport::{CookieJar, Request, Response, Transport, TransportError, spawn_read};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::future::FutureExt as _;
use serde_json::Value;

use crate::chat::{ChatPage, LiveChat};
use crate::data::{
    DataFuture, IconImage, OpenTabs, OpenTabsPut, SessionSummary, ShellChange, ShellData,
    WorkspaceList,
};
use crate::engine::Backend;
use crate::tab_store::TabPage;

/// The workspace cookie (`active-workspace.ts`).
pub const WORKSPACE_COOKIE: &str = "claudius.workspace";

mod early;

/// The reads of a start, as they were sent (GP24).
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct Counts {
    pub workspaces: AtomicUsize,
    pub open_tabs: AtomicUsize,
    pub sessions: AtomicUsize,
}

impl Counts {
    fn add(&self, which: &AtomicUsize) {
        which.fetch_add(1, Ordering::Relaxed);
    }
}

/// Each workspace's page ([`TransportShellData::page`]).
#[derive(Clone)]
struct Pages {
    backend: Arc<Backend>,
    made: Arc<Mutex<HashMap<String, Arc<dyn Transport>>>>,
}

impl Pages {
    fn page(&self, id: &str) -> Arc<dyn Transport> {
        let mut pages = self.made.lock().expect("pages lock");
        pages
            .entry(id.to_owned())
            .or_insert_with(|| {
                let jar = Arc::new(CookieJar::new());
                jar.set(&format!("{WORKSPACE_COOKIE}={id}; Path=/"));
                self.backend.transport(jar)
            })
            .clone()
    }
}

pub struct TransportShellData {
    backend: Arc<Backend>,
    front: Arc<dyn Transport>,
    pages: Pages,
    early: early::Early,
    counts: Arc<Counts>,
    subscribers: Arc<Mutex<Vec<UnboundedSender<ShellChange>>>>,
}

impl TransportShellData {
    pub fn new(backend: Arc<Backend>) -> Self {
        let front = backend.transport(Arc::new(CookieJar::new()));
        TransportShellData {
            pages: Pages {
                backend: backend.clone(),
                made: Arc::default(),
            },
            backend,
            front,
            early: Default::default(),
            counts: Arc::default(),
            subscribers: Arc::default(),
        }
    }

    pub fn backend(&self) -> &Arc<Backend> {
        &self.backend
    }

    /// The front door's transport (the workspace list, `select`).
    pub fn front(&self) -> &Arc<dyn Transport> {
        &self.front
    }

    /// Workspace `id`'s page: a transport whose jar holds its cookie, as
    /// the front door sets it on `/<id>`.
    pub fn page(&self, id: &str) -> Arc<dyn Transport> {
        self.pages.page(id)
    }

    #[doc(hidden)]
    pub fn counts(&self) -> &Counts {
        &self.counts
    }

    fn notify(subscribers: &Mutex<Vec<UnboundedSender<ShellChange>>>, change: ShellChange) {
        subscribers
            .lock()
            .expect("subscribers lock")
            .retain(|tx| tx.unbounded_send(change.clone()).is_ok());
    }

    /// Runs `fut` on the engine's runtime; the caller may poll the answer
    /// from any executor.
    fn on_rt<T: Send + 'static>(
        &self,
        fut: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
    ) -> DataFuture<T> {
        let task = self.backend.handle().spawn(fut);
        async move { task.await.map_err(|e| anyhow::anyhow!("{e}"))? }.boxed()
    }

    /// [`Self::on_rt`] for a read: dropping it stops the request.
    fn read_on_rt<T: Send + 'static>(
        &self,
        fut: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
    ) -> DataFuture<T> {
        let read = spawn_read(&self.backend.handle(), fut);
        async move { read.await.map_err(|e| anyhow::anyhow!("{e}"))? }.boxed()
    }
}

/// `fetch` then `res.ok` or the route's `{error}`.
async fn fetch_ok(t: &Arc<dyn Transport>, req: Request) -> anyhow::Result<Response> {
    let res = t.fetch(req).await.map_err(page_error)?;
    if !res.ok() {
        let msg = res
            .read_json()
            .ok()
            .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| format!("HTTP {}", res.status));
        anyhow::bail!(msg);
    }
    Ok(res)
}

fn page_error(e: TransportError) -> anyhow::Error {
    anyhow::anyhow!("{}: {e}", e.page_text())
}

fn json(res: &Response) -> anyhow::Result<Value> {
    res.read_json().map_err(anyhow::Error::msg)
}

/// `useWorkspaceRedirect`'s read (WorkspaceRedirects.tsx): the error is the
/// message `RedirectError` shows, `HTTP <status>` whatever the body says.
fn read_workspaces(res: Result<Response, TransportError>) -> anyhow::Result<WorkspaceList> {
    let res = res.map_err(|e| {
        // `err.message`, without the class name `String(err)` has.
        let text = e.page_text();
        anyhow::anyhow!("{}", text.strip_prefix("TypeError: ").unwrap_or(text))
    })?;
    if !res.ok() {
        anyhow::bail!("HTTP {}", res.status);
    }
    res.read_json_lone()
        .and_then(|v| WorkspaceList::from_json(&v))
        .map_err(anyhow::Error::msg)
}

async fn open_tabs_of(
    page: &Arc<dyn Transport>,
    workspace_id: &str,
    counts: &Counts,
) -> anyhow::Result<OpenTabs> {
    counts.add(&counts.open_tabs);
    let res = fetch_ok(page, Request::get(open_tabs_url(workspace_id))).await?;
    res.read_json_lone()
        .and_then(|v| OpenTabs::from_json(&v))
        .map_err(anyhow::Error::msg)
}

async fn sessions_of(
    front: &Arc<dyn Transport>,
    workspace_id: &str,
    counts: &Counts,
) -> anyhow::Result<Vec<SessionSummary>> {
    counts.add(&counts.sessions);
    let url = format!("/api/sessions?workspaceId={}", enc(workspace_id));
    let res = fetch_ok(front, Request::get(url)).await?;
    // A row the shell can't read (no id, a status it doesn't know)
    // is left out rather than failing the list.
    let Value::Array(rows) = json(&res)? else {
        anyhow::bail!("the session list isn't an array");
    };
    Ok(rows
        .into_iter()
        .filter_map(|r| serde_json::from_value(r).ok())
        .collect())
}

/// `encodeURIComponent` for an id in a path or a query.
fn enc(s: &str) -> String {
    url_escape(s)
}

/// `openTabsUrl` (`lib/client/open-tabs-scope.ts`): names the workspace on
/// every `/api/sessions/open-tabs` GET/PUT so a shared active-workspace cookie
/// can never leak or clobber another workspace's strip (commit `4d2c5d62`).
pub fn open_tabs_url(workspace_id: &str) -> String {
    if workspace_id.is_empty() {
        "/api/sessions/open-tabs".to_owned()
    } else {
        format!("/api/sessions/open-tabs?workspaceId={}", enc(workspace_id))
    }
}

fn url_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `SideNav`'s enabled set from `GET /api/customizations`: the names
/// (lower-cased) of the customizations with a publish not reverted. `None`
/// for a reply that isn't ok (the rail keeps the gated tiles hidden, as
/// before an answer); an error (no reply, a body the TS would throw on) is
/// the empty set, as the `catch` sets it.
pub fn enabled_customizations(res: Result<&Response, ()>) -> Option<Vec<String>> {
    let Ok(res) = res else {
        return Some(Vec::new());
    };
    if !res.ok() {
        return None;
    }
    let parsed: Option<Value> = json(res).ok();
    let Some(d) = parsed else {
        return Some(Vec::new());
    };
    // `d.customizations.filter(...)` throws unless it's an array.
    let Some(list) = d.get("customizations").and_then(Value::as_array) else {
        return Some(Vec::new());
    };
    let live: Vec<&Value> = d
        .get("publishes")
        .and_then(Value::as_array)
        .map(|ps| {
            ps.iter()
                .filter(|p| p.get("revertedAt").is_none_or(Value::is_null))
                .filter_map(|p| p.get("customizationId"))
                .collect()
        })
        .unwrap_or_default();
    let mut names: Vec<String> = Vec::new();
    for c in list {
        let id = c.get("id");
        if !id.is_some_and(|id| live.contains(&id)) {
            continue;
        }
        // `c.name.toLowerCase()` throws on a non-string.
        let Some(name) = c.get("name").and_then(Value::as_str) else {
            return Some(Vec::new());
        };
        let lower = name.to_lowercase();
        if !names.contains(&lower) {
            names.push(lower);
        }
    }
    Some(names)
}

impl ShellData for TransportShellData {
    fn workspaces(&self) -> DataFuture<WorkspaceList> {
        if let Some(list) = self.early.workspaces() {
            return list;
        }
        self.counts.add(&self.counts.workspaces);
        let t = self.front.clone();
        self.read_on_rt(
            async move { read_workspaces(t.fetch(Request::get("/api/workspaces")).await) },
        )
    }

    fn select_workspace(&self, id: &str) -> DataFuture<()> {
        let t = self.front.clone();
        let url = format!("/api/workspaces/{}/select", enc(id));
        let subscribers = self.subscribers.clone();
        self.on_rt(async move {
            fetch_ok(&t, Request::post(url)).await?;
            Self::notify(&subscribers, ShellChange::Workspaces);
            Ok(())
        })
    }

    fn workspace_status(&self, id: &str) -> DataFuture<u16> {
        // The guard's `fetch` only reads the status (a 404 or not).
        let t = self.front.clone();
        let url = format!("/api/workspaces/{}", enc(id));
        self.on_rt(async move {
            let res = t.fetch(Request::get(url)).await.map_err(page_error)?;
            Ok(res.status)
        })
    }

    fn open_tabs(&self, workspace_id: &str) -> DataFuture<OpenTabs> {
        if let Some(tabs) = self.early.tabs(workspace_id) {
            return tabs;
        }
        let (t, counts) = (self.page(workspace_id), self.counts.clone());
        let id = workspace_id.to_owned();
        self.on_rt(async move { open_tabs_of(&t, &id, &counts).await })
    }

    fn put_open_tabs(&self, workspace_id: &str, body: OpenTabsPut) -> DataFuture<()> {
        self.early.forget();
        let t = self.page(workspace_id);
        let subscribers = self.subscribers.clone();
        let ws = workspace_id.to_owned();
        let url = open_tabs_url(workspace_id);
        self.on_rt(async move {
            let text = js_string::stringify(&serde_json::to_value(&body)?);
            fetch_ok(&t, Request::new("PUT", url).json(text)).await?;
            Self::notify(&subscribers, ShellChange::OpenTabs { workspace_id: ws });
            Ok(())
        })
    }

    fn sessions(&self, workspace_id: &str) -> DataFuture<Vec<SessionSummary>> {
        if let Some(sessions) = self.early.sessions(workspace_id) {
            return sessions;
        }
        let (t, counts) = (self.front.clone(), self.counts.clone());
        let id = workspace_id.to_owned();
        self.on_rt(async move { sessions_of(&t, &id, &counts).await })
    }

    fn create_session(&self, workspace_id: &str) -> DataFuture<String> {
        self.create_session_with_draft(workspace_id, "")
    }

    fn create_session_with_draft(&self, workspace_id: &str, draft: &str) -> DataFuture<String> {
        self.early.forget();
        let t = self.page(workspace_id);
        let subscribers = self.subscribers.clone();
        let ws = workspace_id.to_owned();
        let mut obj = serde_json::Map::new();
        if !workspace_id.is_empty() {
            obj.insert("workspaceId".into(), Value::String(workspace_id.to_owned()));
        }
        if !draft.is_empty() {
            obj.insert("initialDraftText".into(), Value::String(draft.to_owned()));
        }
        let body = Value::Object(obj).to_string();
        self.on_rt(async move {
            let res = fetch_ok(&t, Request::post("/api/sessions").json(body)).await?;
            let v = json(&res)?;
            let id = v
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("no session id in the reply"))?
                .to_owned();
            Self::notify(&subscribers, ShellChange::Sessions { workspace_id: ws });
            Ok(id)
        })
    }

    fn workspace_icon(&self, id: &str) -> DataFuture<Option<IconImage>> {
        let t = self.front.clone();
        let url = format!("/api/workspaces/{}/icon", enc(id));
        self.on_rt(async move {
            let res = t.fetch(Request::get(url)).await.map_err(page_error)?;
            if !res.ok() {
                return Ok(None);
            }
            let content_type = res
                .headers
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            Ok(Some(IconImage {
                bytes: res.body.to_vec(),
                content_type,
            }))
        })
    }

    fn customizations(&self) -> DataFuture<Option<Vec<String>>> {
        let t = self.front.clone();
        self.read_on_rt(async move {
            let res = t.fetch(Request::get("/api/customizations")).await;
            Ok(enabled_customizations(res.as_ref().map_err(|_| ())))
        })
    }

    fn open_chat(&self, workspace_id: &str, href: &str, pathname: &str) -> Option<ChatPage> {
        self.open_chat_on(workspace_id, href, pathname, TabPage::new())
    }

    fn open_chat_on(
        &self,
        workspace_id: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
    ) -> Option<ChatPage> {
        self.early.forget();
        let (chat, ui) = LiveChat::spawn_on(
            &self.backend.handle(),
            self.page(workspace_id),
            workspace_id,
            href,
            pathname,
            page,
        );
        Some(self.watch_chat(workspace_id, chat, ui))
    }

    fn open_resting_chat(
        &self,
        workspace_id: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
        session: &str,
    ) -> Option<ChatPage> {
        let (chat, ui) = LiveChat::spawn_resting_read(
            &self.backend.handle(),
            self.page(workspace_id),
            workspace_id,
            href,
            pathname,
            page,
            session,
            self.early.transcript(session),
        );
        Some(self.watch_chat(workspace_id, chat, ui))
    }

    fn has_live_chat(&self) -> bool {
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<ShellChange> {
        let (tx, rx) = unbounded();
        self.subscribers.lock().expect("subscribers lock").push(tx);
        rx
    }
}

impl TransportShellData {
    /// A mounted chat's page, its session list watched.
    fn watch_chat(
        &self,
        workspace_id: &str,
        chat: LiveChat,
        ui: UnboundedReceiver<claudius_client::effect::Effect>,
    ) -> ChatPage {
        // The chat's session list moving is the shell's cue to re-read the
        // workspace's (see the module docs).
        let subscribers = self.subscribers.clone();
        let ws = workspace_id.to_owned();
        let watch = watch_sessions(&chat, move || {
            let workspace_id = ws.clone();
            Self::notify(&subscribers, ShellChange::Sessions { workspace_id });
        });
        self.backend.handle().spawn(watch);
        ChatPage { chat, ui }
    }
}

/// Calls `moved` each time `chat`'s session list changed, until it is gone.
/// A resting chat has a list once it asked for one (GF140).
pub fn watch_sessions(
    chat: &LiveChat,
    moved: impl Fn() + Send + 'static,
) -> impl Future<Output = ()> + Send + 'static {
    let mut changes = chat.changes();
    async move {
        let mut seen = changes.borrow().state.sessions.clone();
        while changes.changed().await.is_ok() {
            let snap = changes.borrow().clone();
            if snap.resting.is_some() && snap.state.sessions.is_empty() {
                continue;
            }
            if snap.state.sessions != seen {
                seen = snap.state.sessions.clone();
                moved();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use http::HeaderMap;
    use serde_json::json;

    fn res(status: u16, body: Value) -> Response {
        Response {
            status,
            headers: HeaderMap::new(),
            body: Bytes::from(body.to_string()),
        }
    }

    #[test]
    fn the_enabled_set_follows_side_nav() {
        let d = json!({
            "customizations": [
                {"id": "c1", "name": "Docker"},
                {"id": "c2", "name": "Tracker"},
                {"id": "c3", "name": "Database"},
                {"id": "c4", "name": "DOCKER"},
            ],
            "publishes": [
                {"customizationId": "c1", "revertedAt": null},
                {"customizationId": "c2", "revertedAt": 1},
                {"customizationId": "c3"},
                {"customizationId": "c4", "revertedAt": null},
            ],
        });
        assert_eq!(
            enabled_customizations(Ok(&res(200, d))),
            Some(vec!["docker".into(), "database".into()])
        );
        // Not ok: unknown (hidden). Failed or unreadable: the empty set.
        assert_eq!(enabled_customizations(Ok(&res(500, json!({})))), None);
        assert_eq!(enabled_customizations(Err(())), Some(vec![]));
        assert_eq!(
            enabled_customizations(Ok(&res(200, json!({"publishes": []})))),
            Some(vec![])
        );
        // No publishes key: nothing is live.
        assert_eq!(
            enabled_customizations(Ok(&res(
                200,
                json!({"customizations": [{"id": "c1", "name": "Docker"}]})
            ))),
            Some(vec![])
        );
        // GF355: half an emoji in a description hides none.
        let half = Response {
            status: 200,
            headers: HeaderMap::new(),
            body: Bytes::from_static(
                br#"{"customizations":[{"id":"c1","name":"Docker","description":"\ud83d"}],"publishes":[{"customizationId":"c1"}]}"#,
            ),
        };
        assert_eq!(
            enabled_customizations(Ok(&half)),
            Some(vec!["docker".into()])
        );
        // A live one without a string name throws: the empty set.
        assert_eq!(
            enabled_customizations(Ok(&res(
                200,
                json!({"customizations": [{"id": "c1", "name": 3}], "publishes": [{"customizationId": "c1"}]})
            ))),
            Some(vec![])
        );
        let bad = Response {
            status: 200,
            headers: HeaderMap::new(),
            body: Bytes::from_static(b"not json"),
        };
        assert_eq!(enabled_customizations(Ok(&bad)), Some(vec![]));
    }

    #[test]
    fn ids_are_uri_components() {
        assert_eq!(enc("wks_3f2a9c81d0e4"), "wks_3f2a9c81d0e4");
        assert_eq!(enc("a b/c?d&e#é"), "a%20b%2Fc%3Fd%26e%23%C3%A9");
        assert_eq!(enc("-_.!~*'()"), "-_.!~*'()");
    }

    /// GF355: a file holding half an emoji shows, and a save of its siblings
    /// sends the escape back.
    #[test]
    fn half_an_emoji_in_settings_is_read_and_sent_back() {
        use claudius_settings::Scope;
        use claudius_settings::data::{patch_request, read_full, read_save, read_settings};
        use claudius_settings::save::{SavePlan, plan_save};
        let res = |status: u16, body: &str| Response {
            status,
            headers: HeaderMap::new(),
            body: Bytes::from(body.to_owned()),
        };
        let env = r#"{"A":"\ud83d","B":"b"}"#;
        let full = read_full(&res(
            200,
            &format!(r#"{{"scopes":[{{"scope":"user","settings":{{"env":{env}}}}}]}}"#),
        ))
        .unwrap();
        let read = read_settings(&res(200, &format!(r#"{{"settings":{{"env":{env}}}}}"#))).unwrap();
        assert_eq!(full[0].settings, read);
        let mut next = read.clone();
        next["env"]["B"] = json!("c");
        let SavePlan::Patch(patch) = plan_save(&read, &next) else {
            panic!("a patch");
        };
        let sent = patch_request(Scope::User, "", &patch);
        let sent = String::from_utf8(sent.body.unwrap().to_vec()).unwrap();
        assert!(sent.contains(r#""A":"\ud83d""#), "{sent}");
        let failed = read_save(&res(500, r#"{"error":"no \ud83d"}"#)).unwrap_err();
        assert_eq!(failed.message("f"), "no \u{fffd}");
    }
}
