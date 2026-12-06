//! What the Skills page reads and does, as the [`SkillsData`] trait: one
//! method per `fetch` the page makes, each answering what the TS reads out
//! of the response.
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`SkillsData::list`] | `GET /api/skills?cwd=` (page.tsx:110) | the scopes, or `HTTP <status>` / the `res.json()` or fetch error's message |
//! | [`SkillsData::put`] | `PUT /api/skills {scope, cwd, name, raw}` (page.tsx:146, :189) | [`Reply`] |
//! | [`SkillsData::delete`] | `DELETE /api/skills/<name>?scope=&cwd=` (page.tsx:166) | [`Reply`] |
//!
//! [`TransportSkillsData`] sends them through a [`Transport`] (the
//! in-process router, or a remote server);
//! [`crate::fixture::FixtureSkillsData`] answers from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value};

use crate::types::{ScopeFiles, SkillScope, scopes_from_json};

/// A write's answer, as the page reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// `res.ok`.
    Ok,
    /// Not ok: `err?.error ?? res.status`, the text after `save failed: `
    /// / `create failed: ` / `delete failed: `.
    Failed(String),
    /// The fetch rejected: the TS doesn't catch it (the handler's promise
    /// rejects, the page shows nothing). Its message.
    Rejected(String),
}

/// The page's requests (see the module docs).
pub trait SkillsData: Send + Sync + 'static {
    fn list(&self, cwd: &str) -> BoxFuture<'static, Result<Vec<ScopeFiles>, String>>;
    fn put(&self, scope: SkillScope, cwd: &str, name: &str, raw: &str)
    -> BoxFuture<'static, Reply>;
    fn delete(&self, scope: SkillScope, cwd: &str, name: &str) -> BoxFuture<'static, Reply>;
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

    /// `` fetch(`/api/skills${qs}`) ``, `qs` being
    /// `` `?cwd=${encodeURIComponent(cwd)}` `` when `cwd` is non-empty
    /// (page.tsx:109).
    pub fn list(cwd: &str) -> Request {
        if cwd.is_empty() {
            Request::get("/api/skills")
        } else {
            Request::get(format!("/api/skills?cwd={}", encode_uri_component(cwd)))
        }
    }

    /// `PUT /api/skills`, `JSON.stringify({ scope, cwd, name, raw })`
    /// (page.tsx:146).
    pub fn put(scope: SkillScope, cwd: &str, name: &str, raw: &str) -> Request {
        let mut body = Map::new();
        body.insert("scope".into(), scope.as_str().into());
        body.insert("cwd".into(), cwd.into());
        body.insert("name".into(), name.into());
        body.insert("raw".into(), raw.into());
        Request::new("PUT", "/api/skills")
            .header("Content-Type", "application/json")
            .body(js::stringify(&Value::Object(body)))
    }

    /// `` `/api/skills/${encodeURIComponent(name)}?${new URLSearchParams({ scope, cwd })}` ``
    /// (page.tsx:166).
    pub fn delete(scope: SkillScope, cwd: &str, name: &str) -> Request {
        Request::new(
            "DELETE",
            format!(
                "/api/skills/{}?{}",
                encode_uri_component(name),
                search_params(&[("scope", scope.as_str()), ("cwd", cwd)])
            ),
        )
    }
}

/// `await res.json()`: the body (one leading BOM dropped) through
/// `JSON.parse`, or V8's `SyntaxError` message.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    js::json_parse(text)
}

/// `refresh`'s read of `GET /api/skills` (page.tsx:111-113): `HTTP
/// <status>` when not ok, else the JSON's `scopes`.
pub fn read_list(res: &Response) -> Result<Vec<ScopeFiles>, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    scopes_from_json(&res_json(res)?)
}

/// A write's answer (page.tsx:151-157): ok, or
/// `(await res.json().catch(() => null))?.error ?? res.status`.
pub fn read_reply(res: &Response) -> Reply {
    if res.ok() {
        return Reply::Ok;
    }
    let error = res_json(res).ok().and_then(|v| match v.get("error") {
        None | Some(Value::Null) => None,
        e => Some(js::to_string(e)),
    });
    Reply::Failed(error.unwrap_or_else(|| res.status.to_string()))
}

/// A rejected fetch's `err.message`: the transport's page text without its
/// `TypeError: ` (`String(err)` has it, `err.message` doesn't).
pub fn rejection_message(page_text: &str) -> String {
    page_text
        .strip_prefix("TypeError: ")
        .unwrap_or(page_text)
        .to_owned()
}

/// [`SkillsData`] over a [`Transport`], its futures run on the engine's
/// runtime.
pub struct TransportSkillsData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportSkillsData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportSkillsData { transport, rt }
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

impl SkillsData for TransportSkillsData {
    fn list(&self, cwd: &str) -> BoxFuture<'static, Result<Vec<ScopeFiles>, String>> {
        let res = self.send(request::list(cwd));
        async move { read_list(&res.await?) }.boxed()
    }

    fn put(
        &self,
        scope: SkillScope,
        cwd: &str,
        name: &str,
        raw: &str,
    ) -> BoxFuture<'static, Reply> {
        self.reply(request::put(scope, cwd, name, raw))
    }

    fn delete(&self, scope: SkillScope, cwd: &str, name: &str) -> BoxFuture<'static, Reply> {
        self.reply(request::delete(scope, cwd, name))
    }
}
