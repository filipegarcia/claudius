//! What the context and skills overlays read and write, as the
//! [`OverlayData`] trait (the diff overlay reads claudius-git's
//! [`GitData`]: `status` and `diff`).
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`OverlayData::context`] | `GET /api/sessions/<id>/context` (ContextOverlay.tsx:171, SkillsOverlay.tsx:59) | the JSON, or `HTTP <status>` / the fetch's or `res.json()`'s error message |
//! | [`OverlayData::skill_overrides`] | `GET /api/settings/skill-overrides?cwd=` (SkillsOverlay.tsx:75) | `Ok(Some(json))`, `Ok(None)` when not ok, `Err` when the fetch rejected |
//! | [`OverlayData::set_skill_override`] | `POST /api/settings/skill-overrides {cwd, name, value}` (SkillsOverlay.tsx:94) | the ok reply's JSON, else `None` |
//!
//! [`TransportOverlayData`] sends them through a [`Transport`];
//! [`crate::fixture::FixtureOverlayData`] answers from memory.

use std::sync::Arc;

use claudius_git::data::GitData;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value};

/// The overlays' requests (see the module docs).
pub trait OverlayData: Send + Sync + 'static {
    fn context(&self, session_id: &str) -> BoxFuture<'static, Result<Value, String>>;
    fn skill_overrides(&self, cwd: &str) -> BoxFuture<'static, Result<Option<Value>, String>>;
    fn set_skill_override(
        &self,
        cwd: &str,
        name: &str,
        value: &str,
    ) -> BoxFuture<'static, Option<Value>>;
}

/// What the shell hands the overlays: their own routes and the Git page's.
#[derive(Clone)]
pub struct OverlaySources {
    pub data: Arc<dyn OverlayData>,
    pub git: Arc<dyn GitData>,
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

/// Every request the trait sends, as the TS builds it.
pub mod request {
    use super::*;

    /// ContextOverlay's `` `/api/sessions/${sessionId}/context` `` (the id
    /// as is; SkillsOverlay encodes it, and a session id is a UUID either
    /// way).
    pub fn context(session_id: &str) -> Request {
        Request::get(format!(
            "/api/sessions/{}/context",
            encode_uri_component(session_id)
        ))
    }

    pub fn skill_overrides(cwd: &str) -> Request {
        Request::get(format!(
            "/api/settings/skill-overrides?cwd={}",
            encode_uri_component(cwd)
        ))
    }

    /// `JSON.stringify({ cwd, name, value })`.
    pub fn set_skill_override(cwd: &str, name: &str, value: &str) -> Request {
        let mut body = Map::new();
        body.insert("cwd".into(), cwd.into());
        body.insert("name".into(), name.into());
        body.insert("value".into(), value.into());
        Request::new("POST", "/api/settings/skill-overrides")
            .header("Content-Type", "application/json")
            .body(Value::Object(body).to_string())
    }
}

/// `await res.json()`: the body (a leading BOM dropped) parsed.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(text).map_err(|e| e.to_string())
}

/// ContextOverlay's read: `HTTP <status>` when not ok, else the JSON.
pub fn read_context(res: &Response) -> Result<Value, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    res_json(res)
}

/// `r.ok ? r.json() : null`.
pub fn read_ok_json(res: &Response) -> Result<Option<Value>, String> {
    if !res.ok() {
        return Ok(None);
    }
    res_json(res).map(Some)
}

/// A rejected fetch's `err.message` (the page text without `TypeError: `).
pub fn rejection_message(page_text: &str) -> String {
    page_text
        .strip_prefix("TypeError: ")
        .unwrap_or(page_text)
        .to_owned()
}

/// [`OverlayData`] over a [`Transport`], its futures run on the engine's
/// runtime.
pub struct TransportOverlayData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportOverlayData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportOverlayData { transport, rt }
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

impl OverlayData for TransportOverlayData {
    fn context(&self, session_id: &str) -> BoxFuture<'static, Result<Value, String>> {
        let res = self.send(request::context(session_id));
        async move { read_context(&res.await?) }.boxed()
    }

    fn skill_overrides(&self, cwd: &str) -> BoxFuture<'static, Result<Option<Value>, String>> {
        let res = self.send(request::skill_overrides(cwd));
        async move { read_ok_json(&res.await?) }.boxed()
    }

    fn set_skill_override(
        &self,
        cwd: &str,
        name: &str,
        value: &str,
    ) -> BoxFuture<'static, Option<Value>> {
        let res = self.send(request::set_skill_override(cwd, name, value));
        async move { res.await.ok().and_then(|r| read_ok_json(&r).ok().flatten()) }.boxed()
    }
}
