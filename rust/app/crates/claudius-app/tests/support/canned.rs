//! Stream worlds for flow ports (U21d, part 2): [`CannedTransport`], the
//! port of `tests/e2e/helpers/mock-chat.ts`, for specs that mock API
//! replies as well as the stream. Part 1 (the stream through the real
//! engine) is `support/streams.rs`.
//!
//! A Playwright spec mocks requests with `page.route(glob, handler)`; a
//! handler fulfils the request or calls `route.fallback()`, which hands it
//! to the routes registered before it and in the end to the dev server.
//! [`CannedTransport`] is that page: [`CannedTransport::route`] adds a
//! handler (the last one added is asked first, as Playwright asks them),
//! a handler's `None` is `route.fallback()`, and a request no handler
//! takes goes to the fallback transport (the world's engine, as the dev
//! server; without one it answers 404). A handler's [`Reply::abort`] is
//! `route.abort()`: the request fails with no response (U21f). It logs
//! every request, so a spec's counters are [`CannedTransport::count`].
//!
//! [`mock_chat_backend`] registers `mockChatBackend`'s routes: the session
//! POST answers the id, the session's `/stream` replays the events then a
//! bare `{type: "ready", sessionId}` and ends (the EventSource reconnects
//! 3 s later and gets them again, as in Chromium), and the side endpoints
//! the chat polls answer empty. The bodies are the helper's bytes.
//!
//! [`CannedShellData`] puts a shell's chat on the canned page: the chat's
//! requests (boot, stream, sends) and the strip's session and open-tabs
//! calls go through the canned transport, the rest (workspaces, the
//! session list, icons) to the engine.
#![allow(dead_code)] // each includer uses a different part

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use bytes::Bytes;
use claudius_app::chat::{ChatPage, LiveChat};
use claudius_app::data::{
    DataFuture, IconImage, OpenTabs, OpenTabsPut, SessionSummary, ShellChange, ShellData,
    WorkspaceList,
};
use claudius_app::live::TransportShellData;
use claudius_app::tab_store::TabPage;
use claudius_transport::{Request, StreamResponse, Transport, TransportError};
use futures::FutureExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};

/// A request as the canned page saw it: the method uppercased, the URL as
/// the caller wrote it (origin-relative), the body as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub method: String,
    pub url: String,
    pub body: Option<String>,
}

/// The status of a [`Reply::abort`]: no HTTP status, the request fails.
pub const ABORTED: u16 = 0;

/// `route.fulfill({ status, headers, body })`, or `route.abort(reason)`
/// ([`Reply::abort`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

impl Reply {
    /// `{ status: 200, contentType: "application/json", body }`.
    pub fn json(body: impl Into<String>) -> Reply {
        Reply {
            status: 200,
            headers: vec![("content-type", "application/json".into())],
            body: body.into(),
        }
    }

    /// The stream route's fulfil: `sseBody(events)` with the helper's
    /// headers.
    pub fn sse(events: &[Value]) -> Reply {
        Reply {
            status: 200,
            headers: vec![
                ("content-type", "text/event-stream".into()),
                ("cache-control", "no-cache".into()),
                ("connection", "keep-alive".into()),
            ],
            body: sse_body(events),
        }
    }

    /// `route.abort(reason)`: the request fails at the network layer (the
    /// page's `fetch` rejects). No response goes out: [`ABORTED`] only
    /// marks the reply for [`CannedTransport`]'s `send`.
    pub fn abort(reason: &str) -> Reply {
        Reply {
            status: ABORTED,
            headers: vec![],
            body: reason.to_owned(),
        }
    }

    fn response(self) -> StreamResponse {
        let mut headers = HeaderMap::new();
        for (k, v) in &self.headers {
            headers.insert(
                HeaderName::from_static(k),
                HeaderValue::from_str(v).expect("a header value"),
            );
        }
        let body = Bytes::from(self.body);
        StreamResponse {
            status: self.status,
            headers,
            body: Box::pin(futures::stream::once(async move { Ok(body) })),
        }
    }
}

/// `sseBody(events)`: one `data:` frame per event.
pub fn sse_body(events: &[Value]) -> String {
    events.iter().map(|e| format!("data: {e}\n\n")).collect()
}

type Handler = dyn Fn(&Seen) -> Option<Reply> + Send + Sync;

struct Inner {
    routes: Mutex<Vec<(String, Arc<Handler>)>>,
    log: Mutex<Vec<Seen>>,
    fallback: Option<Arc<dyn Transport>>,
}

/// A page whose requests a spec mocks (see the module docs). Clones share
/// the routes and the log.
#[derive(Clone)]
pub struct CannedTransport {
    inner: Arc<Inner>,
}

impl CannedTransport {
    /// No routes yet; what none takes goes to `fallback` (404 without).
    pub fn new(fallback: Option<Arc<dyn Transport>>) -> CannedTransport {
        CannedTransport {
            inner: Arc::new(Inner {
                routes: Mutex::default(),
                log: Mutex::default(),
                fallback,
            }),
        }
    }

    /// `page.route(pattern, handler)`; `None` from the handler is
    /// `route.fallback()`. The pattern is Playwright's URL glob, matched
    /// against the URL on `http://localhost`: `**` is anything, `*`
    /// anything but `/`.
    pub fn route(
        &self,
        pattern: &str,
        handler: impl Fn(&Seen) -> Option<Reply> + Send + Sync + 'static,
    ) {
        self.inner
            .routes
            .lock()
            .unwrap()
            .push((pattern.to_owned(), Arc::new(handler)));
    }

    /// Every request so far, in order.
    pub fn requests(&self) -> Vec<Seen> {
        self.inner.log.lock().unwrap().clone()
    }

    /// How many requests so far had `method` (any, for `None`) and a URL
    /// `pattern` matches.
    pub fn count(&self, method: Option<&str>, pattern: &str) -> usize {
        self.requests()
            .iter()
            .filter(|r| method.is_none_or(|m| r.method.eq_ignore_ascii_case(m)))
            .filter(|r| glob_matches(pattern, &absolute(&r.url)))
            .count()
    }

    /// What the routes answer for `seen`, newest route first; `None`: the
    /// fallback's turn.
    fn answer(&self, seen: &Seen) -> Option<Reply> {
        let routes = self.inner.routes.lock().unwrap().clone();
        let url = absolute(&seen.url);
        routes
            .iter()
            .rev()
            .filter(|(p, _)| glob_matches(p, &url))
            .find_map(|(_, h)| h(seen))
    }
}

#[async_trait]
impl Transport for CannedTransport {
    async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
        let seen = Seen {
            method: req.method.to_ascii_uppercase(),
            url: req.url.clone(),
            body: req
                .body
                .as_ref()
                .map(|b| String::from_utf8_lossy(b).into_owned()),
        };
        self.inner.log.lock().unwrap().push(seen.clone());
        if let Some(reply) = self.answer(&seen) {
            if reply.status == ABORTED {
                return Err(TransportError::Network(reply.body));
            }
            return Ok(reply.response());
        }
        match &self.inner.fallback {
            Some(f) => f.send(req).await,
            None => Ok(Reply {
                status: 404,
                headers: vec![("content-type", "application/json".into())],
                body: json!({ "error": format!("not mocked: {} {}", seen.method, seen.url) })
                    .to_string(),
            }
            .response()),
        }
    }

    fn shared(&self) -> Arc<dyn Transport> {
        Arc::new(self.clone())
    }
}

/// `mockChatBackend(page, sessionId, events, { activeId })`
/// (mock-chat.ts:21-58): five routes on `t`.
pub fn mock_chat_backend(
    t: &CannedTransport,
    session_id: &str,
    events: Vec<Value>,
    active_id: Option<&str>,
) {
    let id = session_id.to_owned();
    t.route("**/api/sessions", move |r| {
        (r.method == "POST").then(|| Reply::json(json!({ "id": id }).to_string()))
    });
    let mut all = events;
    all.push(json!({ "type": "ready", "sessionId": session_id }));
    t.route(
        &format!("**/api/sessions/{session_id}/stream*"),
        move |_| Some(Reply::sse(&all)),
    );
    let tabs = json!({ "activeId": active_id, "tabs": [] }).to_string();
    t.route("**/api/sessions/open-tabs", move |r| {
        Some(Reply::json(if r.method == "GET" {
            tabs.clone()
        } else {
            "{}".to_owned()
        }))
    });
    t.route(
        &format!("**/api/sessions/{session_id}/pending-prompts"),
        |_| Some(Reply::json(r#"{"asks":[],"permissions":[]}"#)),
    );
    t.route("**/api/limits*", |_| {
        Some(Reply::json(
            r#"{"limits":{"sessionUsd":0,"projectDailyUsd":0}}"#,
        ))
    });
}

/// `initEvent(uuid)` (mock-chat.ts:60-62).
pub fn init_event(uuid: &str) -> Value {
    json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": uuid, "model": "claude-sonnet-4-6"}})
}

/// `userText(uuid, text)` (mock-chat.ts:64-66).
pub fn user_text(uuid: &str, text: &str) -> Value {
    json!({"type": "sdk", "message": {"type": "user", "uuid": uuid, "message": {"role": "user", "content": [{"type": "text", "text": text}]}}})
}

/// `assistantText(uuid, text)` (mock-chat.ts:68-73).
pub fn assistant_text(uuid: &str, text: &str) -> Value {
    json!({
        "type": "sdk",
        "message": {"type": "assistant", "uuid": uuid, "message": {"id": format!("msg_{uuid}"), "role": "assistant", "content": [{"type": "text", "text": text}]}},
    })
}

/// An origin-relative URL on `http://localhost`, as the page's URL a
/// Playwright glob is matched against.
fn absolute(url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        url.to_owned()
    } else {
        format!("http://localhost{url}")
    }
}

/// Playwright's URL glob: `**` matches anything, `*` anything but `/`,
/// every other character itself.
pub fn glob_matches(pattern: &str, url: &str) -> bool {
    fn go(p: &[u8], s: &[u8]) -> bool {
        match p {
            [] => s.is_empty(),
            [b'*', b'*', rest @ ..] => (0..=s.len()).any(|i| go(rest, &s[i..])),
            [b'*', rest @ ..] => {
                let stop = s.iter().position(|&c| c == b'/').unwrap_or(s.len());
                (0..=stop).any(|i| go(rest, &s[i..]))
            }
            [c, rest @ ..] => s.first() == Some(c) && go(rest, &s[1..]),
        }
    }
    go(pattern.as_bytes(), url.as_bytes())
}

/// The shell's data with its chat on a canned page (see the module docs).
/// The canned transport's fallback is the workspace's own page
/// (`TransportShellData::page`), so this serves one workspace.
pub struct CannedShellData {
    live: Arc<TransportShellData>,
    canned: CannedTransport,
}

impl CannedShellData {
    pub fn new(live: Arc<TransportShellData>, canned: CannedTransport) -> CannedShellData {
        CannedShellData { live, canned }
    }

    /// `fut` on the engine's runtime (the fallback needs it).
    fn on_rt<T: Send + 'static>(
        &self,
        fut: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
    ) -> DataFuture<T> {
        let task = self.live.backend().handle().spawn(fut);
        async move { task.await.map_err(|e| anyhow::anyhow!("{e}"))? }.boxed()
    }
}

/// The reply's JSON, or its `{error}` / status as the error.
async fn fetch_json(t: CannedTransport, req: Request) -> anyhow::Result<Value> {
    let res = t
        .fetch(req)
        .await
        .map_err(|e| anyhow::anyhow!("{}", e.page_text()))?;
    let v: Value = serde_json::from_slice(&res.body).unwrap_or(Value::Null);
    if !res.ok() {
        let msg = v["error"]
            .as_str()
            .map_or_else(|| format!("HTTP {}", res.status), str::to_owned);
        anyhow::bail!(msg);
    }
    Ok(v)
}

impl ShellData for CannedShellData {
    fn workspaces(&self) -> DataFuture<WorkspaceList> {
        self.live.workspaces()
    }

    fn select_workspace(&self, id: &str) -> DataFuture<()> {
        self.live.select_workspace(id)
    }

    /// The canned `{activeId, tabs}` over the route's defaults (the mock
    /// sends only those two keys; the TS strip reads the others with a
    /// default).
    fn open_tabs(&self, _workspace_id: &str) -> DataFuture<OpenTabs> {
        let t = self.canned.clone();
        self.on_rt(async move {
            let v = fetch_json(t, Request::get("/api/sessions/open-tabs")).await?;
            let mut base = serde_json::to_value(OpenTabs::default())?;
            if let (Some(b), Some(o)) = (base.as_object_mut(), v.as_object()) {
                for (k, x) in o {
                    b.insert(k.clone(), x.clone());
                }
            }
            Ok(serde_json::from_value(base)?)
        })
    }

    fn put_open_tabs(&self, _workspace_id: &str, body: OpenTabsPut) -> DataFuture<()> {
        let t = self.canned.clone();
        self.on_rt(async move {
            let text = serde_json::to_string(&body)?;
            let req = Request::new("PUT", "/api/sessions/open-tabs").json(text);
            fetch_json(t, req).await.map(drop)
        })
    }

    fn sessions(&self, workspace_id: &str) -> DataFuture<Vec<SessionSummary>> {
        self.live.sessions(workspace_id)
    }

    fn create_session(&self, _workspace_id: &str) -> DataFuture<String> {
        let t = self.canned.clone();
        self.on_rt(async move {
            let v = fetch_json(t, Request::post("/api/sessions").json("{}")).await?;
            v["id"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow::anyhow!("no session id in the reply"))
        })
    }

    fn workspace_icon(&self, id: &str) -> DataFuture<Option<IconImage>> {
        self.live.workspace_icon(id)
    }

    fn customizations(&self) -> DataFuture<Option<Vec<String>>> {
        self.live.customizations()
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
        let (chat, ui) = LiveChat::spawn_on(
            &self.live.backend().handle(),
            self.canned.shared(),
            workspace_id,
            href,
            pathname,
            page,
        );
        Some(ChatPage { chat, ui })
    }

    fn open_resting_chat(
        &self,
        workspace_id: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
        session: &str,
    ) -> Option<ChatPage> {
        let (chat, ui) = LiveChat::spawn_resting(
            &self.live.backend().handle(),
            self.canned.shared(),
            workspace_id,
            href,
            pathname,
            page,
            session,
        );
        Some(ChatPage { chat, ui })
    }

    fn has_live_chat(&self) -> bool {
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<ShellChange> {
        self.live.subscribe()
    }
}
