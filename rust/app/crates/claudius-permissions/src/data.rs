//! What the Permissions page reads and does, as the [`PermissionsData`]
//! trait: one method per `fetch` the page and its hooks make, each
//! answering what the TS reads out of the response.
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`PermissionsData::rules`] | `GET /api/settings/permissions` (usePermissions.ts:44) | the normalized rules, or `HTTP <status>` / the `res.json()`, TypeError or fetch error's message |
//! | [`PermissionsData::save`] | `POST /api/settings/permissions {scope, ruleDelta}` or `{scope, patch}` (usePermissions.ts:136, :162, :176, :192) | [`SaveReply`] |
//! | [`PermissionsData::auto_mode`] | `GET /api/settings/auto-mode` (useAutoMode.ts:26) | `autoMode ?? {}`, or the error's message |
//! | [`PermissionsData::update_auto_mode`] | `POST /api/settings/auto-mode {patch}` (useAutoMode.ts:57) | [`Reply`] |
//! | [`PermissionsData::reset_auto_mode`] | `DELETE /api/settings/auto-mode` (useAutoMode.ts:74) | [`Reply`] |
//! | [`PermissionsData::session_id`] | `GET /api/sessions` (page.tsx:69) | the workspace's live session ([`types::pick_session`]) |
//! | [`PermissionsData::denials`] | `GET /api/sessions/<id>/denials` (useRecentDenials.ts:40) | the denials (`[]` for a 404), or the error's message |
//!
//! As in the TS, no request names a `cwd`: the settings routes read the
//! server's own directory for the project and local files.
//!
//! [`TransportPermissionsData`] sends them through a [`Transport`];
//! [`crate::fixture::FixturePermissionsData`] answers from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value};

use crate::types::{self, Flag, RecentDenial, RuleKind, Scope, ScopedRules};

/// A rule added or removed (CC 2.1.323's `ruleDelta`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delta {
    Add(String),
    Remove(String),
}

/// A save the page sends to `POST /api/settings/permissions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Save {
    /// `{scope, ruleDelta: {kind, add: [v]}}` or `{…, remove: [v]}`
    /// (page.tsx:101, :106).
    Rule {
        scope: Scope,
        kind: RuleKind,
        delta: Delta,
    },
    /// `{scope, patch: {<flag>: on}}` (usePermissions.ts:165, :179, :195).
    Flag { scope: Scope, flag: Flag, on: bool },
}

impl Save {
    /// The body, in the TS's key order.
    pub fn body(&self) -> Value {
        let mut body = Map::new();
        match self {
            Save::Rule { scope, kind, delta } => {
                body.insert("scope".into(), scope.as_str().into());
                let mut d = Map::new();
                d.insert("kind".into(), kind.as_str().into());
                let (key, v) = match delta {
                    Delta::Add(v) => ("add", v),
                    Delta::Remove(v) => ("remove", v),
                };
                d.insert(key.into(), Value::Array(vec![v.clone().into()]));
                body.insert("ruleDelta".into(), Value::Object(d));
            }
            Save::Flag { scope, flag, on } => {
                body.insert("scope".into(), scope.as_str().into());
                let mut p = Map::new();
                p.insert(flag.key().into(), (*on).into());
                body.insert("patch".into(), Value::Object(p));
            }
        }
        Value::Object(body)
    }
}

/// A permissions save's answer, as `settle` reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveReply {
    /// `res.ok`, and `await res.json().catch(() => null)`.
    Ok(Option<Value>),
    /// Not ok: the status and `await res.json().catch(() => null)`.
    Failed { status: u16, body: Option<Value> },
    /// The fetch rejected: the TS doesn't catch it (the optimistic change
    /// stays). Its message.
    Rejected(String),
}

/// An auto-mode write's answer (useAutoMode.ts:60-100, CC 2.1.327).
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Ok,
    /// Not ok: the status and `await res.json().catch(() => null)`.
    Failed {
        status: u16,
        body: Option<Value>,
    },
    /// The fetch rejected (caught in CC 2.1.327): its message.
    Rejected(String),
}

/// The page's requests (see the module docs).
pub trait PermissionsData: Send + Sync + 'static {
    fn rules(&self) -> BoxFuture<'static, Result<ScopedRules, String>>;
    fn save(&self, save: &Save) -> BoxFuture<'static, SaveReply>;
    fn auto_mode(&self) -> BoxFuture<'static, Result<Map<String, Value>, String>>;
    fn update_auto_mode(&self, key: &str, value: &Value) -> BoxFuture<'static, Reply>;
    fn reset_auto_mode(&self) -> BoxFuture<'static, Reply>;
    fn session_id(&self, cwd: &str) -> BoxFuture<'static, Option<String>>;
    fn denials(&self, session_id: &str) -> BoxFuture<'static, Result<Vec<RecentDenial>, String>>;
}

/// Every request the trait's methods send, for the transport and the tests
/// that pin them.
pub mod request {
    use super::*;

    fn json_post(method: &str, url: &str, body: &Value) -> Request {
        Request::new(method, url)
            .header("Content-Type", "application/json")
            .body(js::stringify(body))
    }

    /// `fetch("/api/settings/permissions")`.
    pub fn rules() -> Request {
        Request::get("/api/settings/permissions")
    }

    /// `POST /api/settings/permissions`, `JSON.stringify(body)`.
    pub fn save(save: &Save) -> Request {
        json_post("POST", "/api/settings/permissions", &save.body())
    }

    /// `fetch("/api/settings/auto-mode")`.
    pub fn auto_mode() -> Request {
        Request::get("/api/settings/auto-mode")
    }

    /// `POST /api/settings/auto-mode`, `JSON.stringify({ patch })`.
    pub fn update_auto_mode(key: &str, value: &Value) -> Request {
        let mut patch = Map::new();
        patch.insert(key.into(), value.clone());
        let mut body = Map::new();
        body.insert("patch".into(), Value::Object(patch));
        json_post("POST", "/api/settings/auto-mode", &Value::Object(body))
    }

    /// `fetch("/api/settings/auto-mode", { method: "DELETE" })`.
    pub fn reset_auto_mode() -> Request {
        Request::new("DELETE", "/api/settings/auto-mode")
    }

    /// `fetch("/api/sessions")`.
    pub fn sessions() -> Request {
        Request::get("/api/sessions")
    }

    /// `` `/api/sessions/${encodeURIComponent(sessionId)}/denials` ``.
    pub fn denials(session_id: &str) -> Request {
        let id = claudius_core::js_string::encode_uri_component(session_id)
            .unwrap_or_else(|| session_id.to_owned());
        Request::get(format!("/api/sessions/{id}/denials"))
    }
}

/// `await res.json()`: the body (one leading BOM dropped) through
/// `JSON.parse`, or V8's `SyntaxError` message.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    js::json_parse(text)
}

/// The rules GET (usePermissions.ts:45-88).
pub fn read_rules(res: &Response) -> Result<ScopedRules, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    types::scoped_rules_from_json(&res_json(res)?)
}

/// A permissions POST: ok or not, and its JSON or `null`.
pub fn read_save(res: &Response) -> SaveReply {
    let body = res_json(res).ok();
    if res.ok() {
        SaveReply::Ok(body)
    } else {
        SaveReply::Failed {
            status: res.status,
            body,
        }
    }
}

/// The auto-mode GET (useAutoMode.ts:27-33).
pub fn read_auto_mode(res: &Response) -> Result<Map<String, Value>, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    Ok(types::auto_mode_from_json(&res_json(res)?))
}

/// An auto-mode write: `res.ok`, or its status and parsed JSON body
/// (useAutoMode.ts:60-67, CC 2.1.327).
pub fn read_reply(res: &Response) -> Reply {
    if res.ok() {
        Reply::Ok
    } else {
        Reply::Failed {
            status: res.status,
            body: res_json(res).ok(),
        }
    }
}

/// The sessions GET (page.tsx:70-77): `r.json()` whatever the status; a
/// body that doesn't parse is no session.
pub fn read_session_id(res: &Response, cwd: &str) -> Option<String> {
    types::pick_session(&res_json(res).ok()?, cwd)
}

/// The denials GET (useRecentDenials.ts:43-56): a 404 is no denials.
pub fn read_denials(res: &Response) -> Result<Vec<RecentDenial>, String> {
    if !res.ok() {
        if res.status == 404 {
            return Ok(Vec::new());
        }
        return Err(format!("HTTP {}", res.status));
    }
    Ok(types::denials_from_json(&res_json(res)?))
}

/// A rejected fetch's `err.message`: the transport's page text without its
/// `TypeError: `.
pub fn rejection_message(page_text: &str) -> String {
    page_text
        .strip_prefix("TypeError: ")
        .unwrap_or(page_text)
        .to_owned()
}

/// [`PermissionsData`] over a [`Transport`], its futures run on the
/// engine's runtime.
pub struct TransportPermissionsData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportPermissionsData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportPermissionsData { transport, rt }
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

impl PermissionsData for TransportPermissionsData {
    fn rules(&self) -> BoxFuture<'static, Result<ScopedRules, String>> {
        let res = self.send(request::rules());
        async move { read_rules(&res.await?) }.boxed()
    }

    fn save(&self, save: &Save) -> BoxFuture<'static, SaveReply> {
        let res = self.send(request::save(save));
        async move {
            match res.await {
                Ok(r) => read_save(&r),
                Err(e) => SaveReply::Rejected(e),
            }
        }
        .boxed()
    }

    fn auto_mode(&self) -> BoxFuture<'static, Result<Map<String, Value>, String>> {
        let res = self.send(request::auto_mode());
        async move { read_auto_mode(&res.await?) }.boxed()
    }

    fn update_auto_mode(&self, key: &str, value: &Value) -> BoxFuture<'static, Reply> {
        self.reply(request::update_auto_mode(key, value))
    }

    fn reset_auto_mode(&self) -> BoxFuture<'static, Reply> {
        self.reply(request::reset_auto_mode())
    }

    fn session_id(&self, cwd: &str) -> BoxFuture<'static, Option<String>> {
        let res = self.send(request::sessions());
        let cwd = cwd.to_owned();
        async move { read_session_id(&res.await.ok()?, &cwd) }.boxed()
    }

    fn denials(&self, session_id: &str) -> BoxFuture<'static, Result<Vec<RecentDenial>, String>> {
        let res = self.send(request::denials(session_id));
        async move { read_denials(&res.await?) }.boxed()
    }
}
