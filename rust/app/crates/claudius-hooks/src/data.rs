//! What the Hooks page reads and does, as the [`HooksData`] trait: one
//! method per `fetch` of `useHooks` (`lib/client/useHooks.ts`), each
//! answering what the hook reads out of the response.
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`HooksData::list`] | `GET /api/hooks?cwd=` (useHooks.ts:24) | the scopes, or `HTTP <status>` / the `res.json()` or fetch error's message |
//! | [`HooksData::add`] | `POST /api/hooks {scope, cwd, event, group}` (:51) | [`Reply`] |
//! | [`HooksData::remove`] | `DELETE /api/hooks {scope, cwd, event, index, expect}` (:64) | [`Reply`] |
//! | [`HooksData::set_disabled`] | `POST /api/hooks/disabled {scope, cwd, disabled}` (:77) | [`Reply`] |
//!
//! [`TransportHooksData`] sends them through a [`Transport`] (the
//! in-process router, or a remote server);
//! [`crate::fixture::FixtureHooksData`] answers from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value};

use crate::types::{ScopedHooks, SettingsScope, scopes_from_json};

/// A write's answer, as `useHooks` reads it: only `res.ok` matters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// `res.ok`.
    Ok,
    /// Not ok: the status (the page shows nothing).
    Failed(u16),
    /// The fetch rejected: an unhandled rejection in the TS (the page shows
    /// nothing). Its message.
    Rejected(String),
}

/// The page's requests (see the module docs).
pub trait HooksData: Send + Sync + 'static {
    fn list(&self, cwd: &str) -> BoxFuture<'static, Result<Vec<ScopedHooks>, String>>;
    fn add(
        &self,
        scope: SettingsScope,
        cwd: &str,
        event: &str,
        group: &Value,
    ) -> BoxFuture<'static, Reply>;
    fn remove(
        &self,
        scope: SettingsScope,
        cwd: &str,
        event: &str,
        index: usize,
        group: Option<&Value>,
    ) -> BoxFuture<'static, Reply>;
    fn set_disabled(
        &self,
        scope: SettingsScope,
        cwd: &str,
        disabled: bool,
    ) -> BoxFuture<'static, Reply>;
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

/// Every request the trait's methods send, for the transport and the tests
/// that pin them.
pub mod request {
    use super::*;

    fn json(method: &str, url: &str, body: Map<String, Value>) -> Request {
        Request::new(method, url)
            .header("Content-Type", "application/json")
            .body(js::stringify(&Value::Object(body)))
    }

    /// `` fetch(`/api/hooks${qs}`) ``, `qs` being
    /// `` `?cwd=${encodeURIComponent(cwd)}` `` when `cwd` is non-empty
    /// (useHooks.ts:23).
    pub fn list(cwd: &str) -> Request {
        if cwd.is_empty() {
            Request::get("/api/hooks")
        } else {
            Request::get(format!("/api/hooks?cwd={}", encode_uri_component(cwd)))
        }
    }

    /// `POST /api/hooks`, `JSON.stringify({ scope, cwd, event, group })`.
    pub fn add(scope: SettingsScope, cwd: &str, event: &str, group: &Value) -> Request {
        let mut body = Map::new();
        body.insert("scope".into(), scope.as_str().into());
        body.insert("cwd".into(), cwd.into());
        body.insert("event".into(), event.into());
        body.insert("group".into(), group.clone());
        json("POST", "/api/hooks", body)
    }

    /// `DELETE /api/hooks`, `JSON.stringify({ scope, cwd, event, index })`,
    /// and the group meant as `expect`: with another one at `index` the
    /// server removes nothing and answers 409.
    pub fn remove(
        scope: SettingsScope,
        cwd: &str,
        event: &str,
        index: usize,
        group: Option<&Value>,
    ) -> Request {
        let mut body = Map::new();
        body.insert("scope".into(), scope.as_str().into());
        body.insert("cwd".into(), cwd.into());
        body.insert("event".into(), event.into());
        body.insert("index".into(), index.into());
        if let Some(group) = group {
            body.insert("expect".into(), group.clone());
        }
        json("DELETE", "/api/hooks", body)
    }

    /// `POST /api/hooks/disabled`, `JSON.stringify({ scope, cwd, disabled })`.
    pub fn set_disabled(scope: SettingsScope, cwd: &str, disabled: bool) -> Request {
        let mut body = Map::new();
        body.insert("scope".into(), scope.as_str().into());
        body.insert("cwd".into(), cwd.into());
        body.insert("disabled".into(), disabled.into());
        json("POST", "/api/hooks/disabled", body)
    }
}

/// `await res.json()`: the body (one leading BOM dropped) through
/// `JSON.parse`, or V8's `SyntaxError` message.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    js::json_parse(text)
}

/// The read of `GET /api/hooks` (useHooks.ts:25-31): `HTTP <status>` when
/// not ok, else the JSON's `scopes`.
pub fn read_list(res: &Response) -> Result<Vec<ScopedHooks>, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    scopes_from_json(&res_json(res)?)
}

/// A write's answer: `res.ok`, or its status.
pub fn read_reply(res: &Response) -> Reply {
    if res.ok() {
        Reply::Ok
    } else {
        Reply::Failed(res.status)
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

/// [`HooksData`] over a [`Transport`], its futures run on the engine's
/// runtime.
pub struct TransportHooksData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportHooksData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportHooksData { transport, rt }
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

impl HooksData for TransportHooksData {
    fn list(&self, cwd: &str) -> BoxFuture<'static, Result<Vec<ScopedHooks>, String>> {
        let res = self.send(request::list(cwd));
        async move { read_list(&res.await?) }.boxed()
    }

    fn add(
        &self,
        scope: SettingsScope,
        cwd: &str,
        event: &str,
        group: &Value,
    ) -> BoxFuture<'static, Reply> {
        self.reply(request::add(scope, cwd, event, group))
    }

    fn remove(
        &self,
        scope: SettingsScope,
        cwd: &str,
        event: &str,
        index: usize,
        group: Option<&Value>,
    ) -> BoxFuture<'static, Reply> {
        self.reply(request::remove(scope, cwd, event, index, group))
    }

    fn set_disabled(
        &self,
        scope: SettingsScope,
        cwd: &str,
        disabled: bool,
    ) -> BoxFuture<'static, Reply> {
        self.reply(request::set_disabled(scope, cwd, disabled))
    }
}
