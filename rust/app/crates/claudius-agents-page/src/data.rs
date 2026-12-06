//! What the Agents page reads and does, as the [`AgentsData`] trait: one
//! method per `fetch` the page makes, each answering what the TS reads out
//! of the response.
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`AgentsData::list`] | `GET /api/agents?cwd=` (page.tsx:86) | the scopes, or `HTTP <status>` / the `res.json()` or fetch error's message |
//! | [`AgentsData::put`] | `PUT /api/agents {scope, cwd, name, raw}` (page.tsx:184, :218) | [`Reply`] |
//! | [`AgentsData::delete`] | `DELETE /api/agents/<name>?scope=&cwd=` (page.tsx:202) | [`Reply`] |
//! | [`AgentsData::sessions`] | `GET /api/sessions` (page.tsx:116) | the body as JSON (no status check) |
//! | [`AgentsData::session_agents`] | `GET /api/sessions/<id>/agents` (page.tsx:123) | [`LoadedReply`] |
//!
//! [`TransportAgentsData`] sends them through a [`Transport`] (the
//! in-process router, or a remote server);
//! [`crate::fixture::FixtureAgentsData`] answers from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value};

use crate::types::{
    AgentScope, LoadedAgent, ScopeFiles, loaded_agents_from_json, react_text, scopes_from_json,
};

/// A write's answer, as the page reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// `res.ok`.
    Ok,
    /// Not ok: the status, and `body.error` of
    /// `await res.json().catch(() => ({}))` (`None` when it is absent or
    /// `null`, or the body isn't JSON).
    Failed { status: u16, error: Option<Value> },
    /// The handler throws before it changes anything: the fetch rejected,
    /// or the error body was JSON `null` (`body.error` on `null`). Its
    /// message; the TS doesn't catch it, so the page shows nothing.
    Rejected(String),
}

/// The SDK's loaded agents, as the banner's effect reads them
/// (page.tsx:123-133).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadedReply {
    /// `setLoadedAgents(Array.isArray(d.agents) ? d.agents : [])`.
    Agents(Vec<LoadedAgent>),
    /// `setLoadedError(..)` with a truthy value, as React prints it.
    Error(String),
    /// `setLoadedError(..)` with a falsy `body.error` (`false`, `0`, `""`):
    /// the banner stays on "Loading SDK-reported agents…".
    Silent,
}

/// The page's requests (see the module docs).
pub trait AgentsData: Send + Sync + 'static {
    fn list(&self, cwd: &str) -> BoxFuture<'static, Result<Vec<ScopeFiles>, String>>;
    fn put(&self, scope: AgentScope, cwd: &str, name: &str, raw: &str)
    -> BoxFuture<'static, Reply>;
    fn delete(&self, scope: AgentScope, cwd: &str, name: &str) -> BoxFuture<'static, Reply>;
    /// The live sessions: the body as JSON, or the fetch's or
    /// `JSON.parse`'s error message.
    fn sessions(&self) -> BoxFuture<'static, Result<Value, String>>;
    /// `id` is `String(sessionId)`.
    fn session_agents(&self, id: &str) -> BoxFuture<'static, LoadedReply>;
}

/// `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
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

/// `URLSearchParams.toString()`: `application/x-www-form-urlencoded`.
pub fn search_params(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| {
        let mut o = String::new();
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                    o.push(char::from(b))
                }
                b' ' => o.push('+'),
                _ => o.push_str(&format!("%{b:02X}")),
            }
        }
        o
    };
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Every request the trait's methods send, for the transport and the tests
/// that pin them.
pub mod request {
    use super::*;

    /// `` fetch(`/api/agents${qs}`) ``, `qs` being
    /// `` `?cwd=${encodeURIComponent(cwd)}` `` when `cwd` is non-empty
    /// (page.tsx:85).
    pub fn list(cwd: &str) -> Request {
        if cwd.is_empty() {
            Request::get("/api/agents")
        } else {
            Request::get(format!("/api/agents?cwd={}", encode_uri_component(cwd)))
        }
    }

    /// `PUT /api/agents`, `JSON.stringify({ scope, cwd, name, raw })`
    /// (page.tsx:187, :221).
    pub fn put(scope: AgentScope, cwd: &str, name: &str, raw: &str) -> Request {
        let mut body = Map::new();
        body.insert("scope".into(), scope.as_str().into());
        body.insert("cwd".into(), cwd.into());
        body.insert("name".into(), name.into());
        body.insert("raw".into(), raw.into());
        Request::new("PUT", "/api/agents")
            .header("Content-Type", "application/json")
            .body(js::stringify(&Value::Object(body)))
    }

    /// `` `/api/agents/${encodeURIComponent(name)}?${new URLSearchParams({ scope, cwd })}` ``
    /// (page.tsx:201).
    pub fn delete(scope: AgentScope, cwd: &str, name: &str) -> Request {
        Request::new(
            "DELETE",
            format!(
                "/api/agents/{}?{}",
                encode_uri_component(name),
                search_params(&[("scope", scope.as_str()), ("cwd", cwd)])
            ),
        )
    }

    /// `fetch("/api/sessions")` (page.tsx:116).
    pub fn sessions() -> Request {
        Request::get("/api/sessions")
    }

    /// `` fetch(`/api/sessions/${encodeURIComponent(sid)}/agents`) ``
    /// (page.tsx:123).
    pub fn session_agents(id: &str) -> Request {
        Request::get(format!("/api/sessions/{}/agents", encode_uri_component(id)))
    }
}

/// `await res.json()`: the body (one leading BOM dropped) through
/// `JSON.parse`, or V8's `SyntaxError` message.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    js::json_parse(text)
}

/// `refresh`'s read of `GET /api/agents` (page.tsx:87-89): `HTTP <status>`
/// when not ok, else the JSON's `scopes`.
pub fn read_list(res: &Response) -> Result<Vec<ScopeFiles>, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    scopes_from_json(&res_json(res)?)
}

/// `(await res.json().catch(() => ({})))`, then `.error`: `Err` is the
/// `TypeError` a `null` body throws.
fn error_field(res: &Response) -> Result<Option<Value>, String> {
    match res_json(res) {
        Ok(Value::Null) => Err("Cannot read properties of null (reading 'error')".into()),
        Ok(body) => Ok(js::prop(Some(&body), "error")
            .filter(|e| !e.is_null())
            .cloned()),
        Err(_) => Ok(None),
    }
}

/// A write's answer (page.tsx:189-195, :205, :228).
pub fn read_reply(res: &Response) -> Reply {
    if res.ok() {
        return Reply::Ok;
    }
    match error_field(res) {
        Ok(error) => Reply::Failed {
            status: res.status,
            error,
        },
        Err(e) => Reply::Rejected(e),
    }
}

/// The SDK list's answer (page.tsx:124-130): not ok, `body.error ??
/// "HTTP <status>"`; ok, the JSON's `agents`.
pub fn read_session_agents(res: &Response) -> LoadedReply {
    if !res.ok() {
        return match error_field(res) {
            Err(e) => LoadedReply::Error(e),
            Ok(None) => LoadedReply::Error(format!("HTTP {}", res.status)),
            Ok(Some(e)) if js::truthy(&e) => LoadedReply::Error(react_text(&e)),
            Ok(Some(_)) => LoadedReply::Silent,
        };
    }
    match res_json(res).and_then(|d| loaded_agents_from_json(&d)) {
        Ok(agents) => LoadedReply::Agents(agents),
        Err(e) => LoadedReply::Error(e),
    }
}

/// A rejected fetch's `err.message`: the transport's page text without its
/// `TypeError: ` (`String(err)` has it, `err.message` doesn't).
pub fn rejection_message(page_text: &str) -> String {
    page_text
        .strip_prefix("TypeError: ")
        .unwrap_or(page_text)
        .to_owned()
}

/// [`AgentsData`] over a [`Transport`], its futures run on the engine's
/// runtime.
pub struct TransportAgentsData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportAgentsData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportAgentsData { transport, rt }
    }

    /// Sends `req` on the runtime: the response, or the rejection's
    /// message.
    fn send(&self, req: Request) -> BoxFuture<'static, Result<Response, String>> {
        let t = self.transport.clone();
        let task = self.rt.spawn(async move {
            t.fetch(req)
                .await
                .map_err(|e| rejection_message(e.page_text()))
        });
        async move { task.await.map_err(|e| e.to_string())? }.boxed()
    }

    fn reply(&self, req: Request) -> BoxFuture<'static, Reply> {
        let res = self.send(req);
        async move {
            match res.await {
                Ok(r) => read_reply(&r),
                Err(e) => Reply::Rejected(e),
            }
        }
        .boxed()
    }
}

impl AgentsData for TransportAgentsData {
    fn list(&self, cwd: &str) -> BoxFuture<'static, Result<Vec<ScopeFiles>, String>> {
        let res = self.send(request::list(cwd));
        async move { read_list(&res.await?) }.boxed()
    }

    fn put(
        &self,
        scope: AgentScope,
        cwd: &str,
        name: &str,
        raw: &str,
    ) -> BoxFuture<'static, Reply> {
        self.reply(request::put(scope, cwd, name, raw))
    }

    fn delete(&self, scope: AgentScope, cwd: &str, name: &str) -> BoxFuture<'static, Reply> {
        self.reply(request::delete(scope, cwd, name))
    }

    fn sessions(&self) -> BoxFuture<'static, Result<Value, String>> {
        let res = self.send(request::sessions());
        async move { res_json(&res.await?) }.boxed()
    }

    fn session_agents(&self, id: &str) -> BoxFuture<'static, LoadedReply> {
        let res = self.send(request::session_agents(id));
        async move {
            match res.await {
                Ok(r) => read_session_agents(&r),
                Err(e) => LoadedReply::Error(e),
            }
        }
        .boxed()
    }
}
