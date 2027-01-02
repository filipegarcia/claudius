//! What the MCP page reads and does, as the [`McpData`] trait: one method
//! per `fetch` the page and `useMcp` make, each answering what the TS reads
//! out of the response.
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`McpData::sessions`] | `GET /api/sessions` | the body as JSON (no status check) |
//! | [`McpData::list`] | `GET /api/mcp?cwd=&sessionId=` | the list, or `HTTP <status>` / the `res.json()` or fetch error's message |
//! | [`McpData::upsert`] | `POST /api/mcp {scope, cwd, name, config}` | `res.ok` |
//! | [`McpData::remove`] | `DELETE /api/mcp/<name>?scope=&cwd=` | `res.ok` |
//! | [`McpData::reconnect`] | `POST /api/mcp/<name>/reconnect?sessionId=` | `res.ok` |
//! | [`McpData::sign_in`] | `POST /api/mcp/<name>/sign-in {sessionId}` | the page to open, if any |
//! | [`McpData::finish_sign_in`] | `POST /api/mcp/<name>/sign-in/callback {sessionId, callbackUrl}` | `res.ok` |
//! | [`McpData::toggle`] | `POST /api/mcp/<name>/toggle {sessionId, enabled}` | `res.ok` |
//!
//! A rejected fetch on a `res.ok` call is `false`: the TS throws there,
//! and the page shows nothing either way. [`TransportMcpData`] sends them
//! through a [`Transport`] (the in-process router, or a remote server);
//! [`crate::fixture::FixtureMcpData`] answers from memory.

use std::sync::Arc;

use claudius_core::js_string;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value};

use crate::types::{McpList, Scope};

/// An answer: the value, or the error text the page shows.
pub type McpFuture<T> = BoxFuture<'static, Result<T, String>>;

/// The page's requests (see the module docs).
pub trait McpData: Send + Sync + 'static {
    fn sessions(&self) -> McpFuture<Value>;
    fn list(&self, cwd: &str, session: Option<&str>) -> McpFuture<McpList>;
    fn upsert(&self, scope: Scope, cwd: &str, name: &str, config: &Value) -> McpFuture<()>;
    /// `scope` as the row has it (a live-only row's can be any string).
    fn remove(&self, scope: &str, cwd: &str, name: &str) -> McpFuture<()>;
    fn reconnect(&self, name: &str, session: &str) -> McpFuture<()>;
    /// The page to sign in on; `None` when the server takes the sign-in it
    /// has.
    fn sign_in(&self, name: &str, session: &str) -> McpFuture<Option<String>>;
    /// `callback`: the address the browser was sent to. Only for the request:
    /// not to be kept or logged.
    fn finish_sign_in(&self, name: &str, session: &str, callback: &str) -> McpFuture<()>;
    fn toggle(&self, name: &str, session: &str, enabled: bool) -> BoxFuture<'static, bool>;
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

fn post_json(url: String, body: &Value) -> Request {
    Request::post(url)
        .header("Content-Type", "application/json")
        .body(js_string::stringify(body))
}

/// Every request the trait's methods send, for the transport and the tests
/// that pin them.
pub mod request {
    use super::*;

    /// `fetch("/api/sessions")`.
    pub fn sessions() -> Request {
        Request::get("/api/sessions")
    }

    /// `` fetch(`/api/mcp?${params}`) ``: `cwd` when non-empty, then
    /// `sessionId` when there is one.
    pub fn list(cwd: &str, session: Option<&str>) -> Request {
        let mut pairs = Vec::new();
        if !cwd.is_empty() {
            pairs.push(("cwd", cwd));
        }
        if let Some(s) = session.filter(|s| !s.is_empty()) {
            pairs.push(("sessionId", s));
        }
        Request::get(format!("/api/mcp?{}", search_params(&pairs)))
    }

    /// `JSON.stringify({ scope, cwd, name, config })`.
    pub fn upsert(scope: Scope, cwd: &str, name: &str, config: &Value) -> Request {
        let mut body = Map::new();
        body.insert("scope".into(), scope.as_str().into());
        body.insert("cwd".into(), cwd.into());
        body.insert("name".into(), name.into());
        body.insert("config".into(), config.clone());
        post_json("/api/mcp".into(), &Value::Object(body))
    }

    /// `` `/api/mcp/${encodeURIComponent(name)}?${new URLSearchParams({ scope })}` ``
    /// plus `cwd` when non-empty.
    pub fn remove(scope: &str, cwd: &str, name: &str) -> Request {
        let mut pairs = vec![("scope", scope)];
        if !cwd.is_empty() {
            pairs.push(("cwd", cwd));
        }
        Request::new(
            "DELETE",
            format!(
                "/api/mcp/{}?{}",
                encode_uri_component(name),
                search_params(&pairs)
            ),
        )
    }

    pub fn reconnect(name: &str, session: &str) -> Request {
        Request::post(format!(
            "/api/mcp/{}/reconnect?sessionId={}",
            encode_uri_component(name),
            encode_uri_component(session)
        ))
    }

    /// The server's own route (GF505).
    pub fn sign_in(name: &str, session: &str) -> Request {
        post_json(
            format!("/api/mcp/{}/sign-in", encode_uri_component(name)),
            &serde_json::json!({"sessionId": session}),
        )
    }

    pub fn finish_sign_in(name: &str, session: &str, callback: &str) -> Request {
        post_json(
            format!("/api/mcp/{}/sign-in/callback", encode_uri_component(name)),
            &serde_json::json!({"sessionId": session, "callbackUrl": callback}),
        )
    }

    /// `JSON.stringify({ sessionId, enabled })`.
    pub fn toggle(name: &str, session: &str, enabled: bool) -> Request {
        let mut body = Map::new();
        body.insert("sessionId".into(), session.into());
        body.insert("enabled".into(), enabled.into());
        post_json(
            format!("/api/mcp/{}/toggle", encode_uri_component(name)),
            &Value::Object(body),
        )
    }
}

/// `await res.json()`: the body (one leading BOM dropped) through
/// `JSON.parse`, or V8's `SyntaxError` message.
/// Half an emoji stays as it is, since what is read here is written back.
pub fn res_json(res: &Response) -> Result<Value, String> {
    res.read_json_lone()
}

/// `typeof body?.error === "string" && body.error ? body.error : "HTTP <status>"`
/// (useMcp.ts:157, :205, :226, :252, :287).
pub fn read_error(res: &Response) -> String {
    if let Ok(Value::Object(map)) = res_json(res)
        && let Some(Value::String(s)) = map.get("error")
        && !s.is_empty()
    {
        return s.clone();
    }
    format!("HTTP {}", res.status)
}

/// `useMcp`'s read of `GET /api/mcp`: the body's `error` or `HTTP <status>`
/// when not ok, else the JSON (its `SyntaxError`'s message when it isn't); a
/// `null` body throws reading `.configured`.
pub fn read_list(res: &Response) -> Result<McpList, String> {
    if !res.ok() {
        return Err(read_error(res));
    }
    let d = res_json(res)?;
    if d.is_null() {
        return Err("Cannot read properties of null (reading 'configured')".into());
    }
    Ok(McpList::from_json(&d))
}

/// A rejected fetch's `err.message`: the transport's page text without its
/// `TypeError: ` (`String(err)` has it, `err.message` doesn't).
pub fn rejection_message(page_text: &str) -> String {
    page_text
        .strip_prefix("TypeError: ")
        .unwrap_or(page_text)
        .to_owned()
}

/// [`McpData`] over a [`Transport`], its futures run on the engine's
/// runtime.
pub struct TransportMcpData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportMcpData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportMcpData { transport, rt }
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

    fn ok(&self, req: Request) -> BoxFuture<'static, bool> {
        let res = self.send(req);
        async move { res.await.is_ok_and(|r| r.ok()) }.boxed()
    }

    fn unit(&self, req: Request) -> McpFuture<()> {
        let res = self.send(req);
        async move {
            let r = res.await?;
            if r.ok() { Ok(()) } else { Err(read_error(&r)) }
        }
        .boxed()
    }
}

impl McpData for TransportMcpData {
    fn sessions(&self) -> McpFuture<Value> {
        let res = self.send(request::sessions());
        async move { res_json(&res.await?) }.boxed()
    }

    fn list(&self, cwd: &str, session: Option<&str>) -> McpFuture<McpList> {
        let res = self.send(request::list(cwd, session));
        async move { read_list(&res.await?) }.boxed()
    }

    fn upsert(&self, scope: Scope, cwd: &str, name: &str, config: &Value) -> McpFuture<()> {
        self.unit(request::upsert(scope, cwd, name, config))
    }

    fn remove(&self, scope: &str, cwd: &str, name: &str) -> McpFuture<()> {
        self.unit(request::remove(scope, cwd, name))
    }

    fn reconnect(&self, name: &str, session: &str) -> McpFuture<()> {
        self.unit(request::reconnect(name, session))
    }

    fn sign_in(&self, name: &str, session: &str) -> McpFuture<Option<String>> {
        let res = self.send(request::sign_in(name, session));
        async move {
            let r = res.await?;
            if !r.ok() {
                return Err(read_error(&r));
            }
            let reply = res_json(&r)?;
            Ok(reply["authUrl"].as_str().map(str::to_owned))
        }
        .boxed()
    }

    fn finish_sign_in(&self, name: &str, session: &str, callback: &str) -> McpFuture<()> {
        self.unit(request::finish_sign_in(name, session, callback))
    }

    fn toggle(&self, name: &str, session: &str, enabled: bool) -> BoxFuture<'static, bool> {
        self.ok(request::toggle(name, session, enabled))
    }
}
