//! What the Plugins page reads and does, as the [`PluginsData`] trait: one
//! method per `fetch` the page and its `usePlugins` hook make, each
//! answering what the TS reads out of the response.
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`PluginsData::sessions`] | `GET /api/sessions` (page.tsx:65) | the rows, `None` when not an array; the error (`.catch`) |
//! | [`PluginsData::list`] | `GET /api/plugins?cwd=&sessionId=` (usePlugins.ts:53) | [`Listing`], or `HTTP <status>` / the error's message |
//! | [`PluginsData::available`] | `GET /api/plugins/available` (usePlugins.ts:81) | the catalog, or the error (the page shows `[]`) |
//! | [`PluginsData::toggle`] | `POST /api/plugins {kind: "toggle", scope, cwd, pluginId, enabled}` (usePlugins.ts:107) | [`Reply`] |
//! | [`PluginsData::set_option`] | `POST /api/plugins {kind: "plugin-config", scope, cwd, pluginId, name, value?}` (usePlugins.ts:170) | [`Reply`] |
//! | [`PluginsData::marketplace`] | `POST /api/plugins {kind: "marketplaces", cwd, scope, op, …}` (usePlugins.ts:130) | [`Reply`] |
//! | [`PluginsData::reload`] | `POST /api/plugins/reload?sessionId=` (usePlugins.ts:190) | `res.ok`, or the rejection |
//! | [`PluginsData::install`] | `POST /api/sessions/<id>/input {text}` (usePlugins.ts:213) | [`Reply`] |
//!
//! [`TransportPluginsData`] sends them through a [`Transport`] (the
//! in-process router, or a remote server);
//! [`crate::fixture::FixturePluginsData`] answers from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_core::js_string;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value};

use crate::marketplaces::Op;
use crate::types::{
    AvailablePlugin, Listing, Scope, SessionRow, available_from_json, listing_from_json,
    sessions_from_json,
};

/// A write's answer, as the hook reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// `res.ok`.
    Ok,
    /// HTTP 409 Conflict (CC 2.1.330 — e.g. stale policy list on Remove;
    /// marketplaceOp reloads the list).
    Conflict(String),
    /// Not ok (non-409): `err?.error ?? \`HTTP ${res.status}\``.
    Failed(String),
    /// The fetch rejected: the TS doesn't catch it (the handler's promise
    /// rejects, the page changes nothing). Its message.
    Rejected(String),
}

/// The page's requests (see the module docs).
pub trait PluginsData: Send + Sync + 'static {
    fn sessions(&self) -> BoxFuture<'static, Result<Option<Vec<SessionRow>>, String>>;
    fn list(
        &self,
        cwd: &str,
        session_id: Option<&str>,
    ) -> BoxFuture<'static, Result<Listing, String>>;
    fn available(&self) -> BoxFuture<'static, Result<Vec<AvailablePlugin>, String>>;
    fn toggle(
        &self,
        scope: Scope,
        cwd: &str,
        plugin_id: &str,
        enabled: bool,
    ) -> BoxFuture<'static, Reply>;
    /// One option's value in a scope's `pluginConfigs` (`None` clears
    /// it).
    fn set_option(
        &self,
        scope: Scope,
        cwd: &str,
        plugin_id: &str,
        name: &str,
        value: Option<&Value>,
    ) -> BoxFuture<'static, Reply>;
    /// One structural change to a scope's marketplaces (add-extra,
    /// remove-extra, remove-policy).
    fn marketplace(&self, scope: Scope, cwd: &str, op: &Op) -> BoxFuture<'static, Reply>;
    fn reload(&self, session_id: &str) -> BoxFuture<'static, Result<bool, String>>;
    fn install(&self, session_id: &str, text: &str) -> BoxFuture<'static, Reply>;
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

    /// `fetch("/api/sessions")` (page.tsx:65).
    pub fn sessions() -> Request {
        Request::get("/api/sessions")
    }

    /// `` fetch(`/api/plugins?${params}`) ``: `cwd` when non-empty, then
    /// `sessionId` when set (usePlugins.ts:50-53).
    pub fn list(cwd: &str, session_id: Option<&str>) -> Request {
        let mut pairs = Vec::new();
        if !cwd.is_empty() {
            pairs.push(("cwd", cwd));
        }
        if let Some(id) = session_id.filter(|id| !id.is_empty()) {
            pairs.push(("sessionId", id));
        }
        Request::get(format!("/api/plugins?{}", search_params(&pairs)))
    }

    /// `fetch("/api/plugins/available")` (usePlugins.ts:81).
    pub fn available() -> Request {
        Request::get("/api/plugins/available")
    }

    fn post_json(url: String, body: Map<String, Value>) -> Request {
        Request::new("POST", url)
            .header("Content-Type", "application/json")
            .body(js_string::stringify(&Value::Object(body)))
    }

    /// `POST /api/plugins`, `JSON.stringify({ kind: "toggle", scope, cwd,
    /// pluginId, enabled })` (usePlugins.ts:107).
    pub fn toggle(scope: Scope, cwd: &str, plugin_id: &str, enabled: bool) -> Request {
        let mut body = Map::new();
        body.insert("kind".into(), "toggle".into());
        body.insert("scope".into(), scope.as_str().into());
        body.insert("cwd".into(), cwd.into());
        body.insert("pluginId".into(), plugin_id.into());
        body.insert("enabled".into(), enabled.into());
        post_json("/api/plugins".into(), body)
    }

    /// `POST /api/plugins`, `JSON.stringify({ kind: "plugin-config", scope,
    /// cwd, pluginId, name, value })` (usePlugins.ts:170): an `undefined`
    /// value (a clear) leaves the key out.
    pub fn plugin_config(
        scope: Scope,
        cwd: &str,
        plugin_id: &str,
        name: &str,
        value: Option<&Value>,
    ) -> Request {
        let mut body = Map::new();
        body.insert("kind".into(), "plugin-config".into());
        body.insert("scope".into(), scope.as_str().into());
        body.insert("cwd".into(), cwd.into());
        body.insert("pluginId".into(), plugin_id.into());
        body.insert("name".into(), name.into());
        if let Some(v) = value {
            body.insert("value".into(), v.clone());
        }
        post_json("/api/plugins".into(), body)
    }

    /// `POST /api/plugins`, `JSON.stringify({ kind: "marketplaces", cwd,
    /// ...body })` (usePlugins.ts:133) with the body of each op
    /// (:147, :151, :156): `{scope, op, name, source}`, `{scope, op, name}`
    /// or `{scope, op, list, index}`.
    pub fn marketplaces(scope: Scope, cwd: &str, op: &Op) -> Request {
        let mut body = Map::new();
        body.insert("kind".into(), "marketplaces".into());
        body.insert("cwd".into(), cwd.into());
        body.insert("scope".into(), scope.as_str().into());
        body.insert("op".into(), op.as_str().into());
        match op {
            Op::AddExtra { name, source } => {
                body.insert("name".into(), name.as_str().into());
                body.insert("source".into(), source.clone());
            }
            Op::RemoveExtra { name } => {
                body.insert("name".into(), name.as_str().into());
            }
            Op::RemovePolicy {
                list,
                index,
                expected,
            } => {
                body.insert("list".into(), list.as_str().into());
                body.insert("index".into(), (*index).into());
                body.insert("expected".into(), expected.to_expected_json());
            }
        }
        post_json("/api/plugins".into(), body)
    }

    /// `` POST /api/plugins/reload?sessionId=${encodeURIComponent(id)} ``
    /// (usePlugins.ts:190), no body.
    pub fn reload(session_id: &str) -> Request {
        Request::new(
            "POST",
            format!(
                "/api/plugins/reload?sessionId={}",
                encode_uri_component(session_id)
            ),
        )
    }

    /// `` POST /api/sessions/${encodeURIComponent(id)}/input ``,
    /// `JSON.stringify({ text })` (usePlugins.ts:213).
    pub fn install(session_id: &str, text: &str) -> Request {
        let mut body = Map::new();
        body.insert("text".into(), text.into());
        post_json(
            format!("/api/sessions/{}/input", encode_uri_component(session_id)),
            body,
        )
    }
}

/// `await res.json()`: the body (one leading BOM dropped) through
/// `JSON.parse`, or V8's `SyntaxError` message.
/// Half an emoji stays as it is, since what is read here is written back.
pub fn res_json(res: &Response) -> Result<Value, String> {
    res.read_json_lone()
}

/// `refresh`'s read (usePlugins.ts:54-65): `HTTP <status>` when not ok,
/// else the listing.
pub fn read_list(res: &Response) -> Result<Listing, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    Ok(listing_from_json(&res_json(res)?))
}

/// `refreshAvailable`'s read (usePlugins.ts:95-99, CC 2.1.331): reads
/// `body.error` when non-empty string, else `HTTP <status>`; on ok,
/// `d.plugins ?? []`.
pub fn read_available(res: &Response) -> Result<Vec<AvailablePlugin>, String> {
    if !res.ok() {
        let error = res_json(res).ok().and_then(|v| {
            v.get("error")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        });
        return Err(error.unwrap_or_else(|| format!("HTTP {}", res.status)));
    }
    Ok(available_from_json(&res_json(res)?))
}

/// The sessions read (page.tsx:66-74): `r.json()` whatever the status;
/// `None` when it isn't an array.
pub fn read_sessions(res: &Response) -> Result<Option<Vec<SessionRow>>, String> {
    Ok(sessions_from_json(&res_json(res)?))
}

/// A write's answer (usePlugins.ts:137-138, :160-162): ok, 409 Conflict, or
/// `(await res.json().catch(() => null))?.error ?? \`HTTP ${res.status}\``.
pub fn read_reply(res: &Response) -> Reply {
    if res.ok() {
        return Reply::Ok;
    }
    let error = res_json(res)
        .ok()
        .and_then(|v| match v.get("error") {
            None | Some(Value::Null) => None,
            e => Some(js::to_string(e)),
        })
        .unwrap_or_else(|| format!("HTTP {}", res.status));
    if res.status == 409 {
        Reply::Conflict(error)
    } else {
        Reply::Failed(error)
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

/// [`PluginsData`] over a [`Transport`], its futures run on the engine's
/// runtime.
pub struct TransportPluginsData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportPluginsData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportPluginsData { transport, rt }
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

impl PluginsData for TransportPluginsData {
    fn sessions(&self) -> BoxFuture<'static, Result<Option<Vec<SessionRow>>, String>> {
        let res = self.send(request::sessions());
        async move { read_sessions(&res.await?) }.boxed()
    }

    fn list(
        &self,
        cwd: &str,
        session_id: Option<&str>,
    ) -> BoxFuture<'static, Result<Listing, String>> {
        let res = self.send(request::list(cwd, session_id));
        async move { read_list(&res.await?) }.boxed()
    }

    fn available(&self) -> BoxFuture<'static, Result<Vec<AvailablePlugin>, String>> {
        let res = self.send(request::available());
        async move { read_available(&res.await?) }.boxed()
    }

    fn toggle(
        &self,
        scope: Scope,
        cwd: &str,
        plugin_id: &str,
        enabled: bool,
    ) -> BoxFuture<'static, Reply> {
        self.reply(request::toggle(scope, cwd, plugin_id, enabled))
    }

    fn set_option(
        &self,
        scope: Scope,
        cwd: &str,
        plugin_id: &str,
        name: &str,
        value: Option<&Value>,
    ) -> BoxFuture<'static, Reply> {
        self.reply(request::plugin_config(scope, cwd, plugin_id, name, value))
    }

    fn marketplace(&self, scope: Scope, cwd: &str, op: &Op) -> BoxFuture<'static, Reply> {
        self.reply(request::marketplaces(scope, cwd, op))
    }

    fn reload(&self, session_id: &str) -> BoxFuture<'static, Result<bool, String>> {
        let res = self.send(request::reload(session_id));
        async move { Ok(res.await?.ok()) }.boxed()
    }

    fn install(&self, session_id: &str, text: &str) -> BoxFuture<'static, Reply> {
        self.reply(request::install(session_id, text))
    }
}
