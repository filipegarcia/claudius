//! What the Keybindings page reads and does, as the [`KeybindingsData`]
//! trait: one method per `fetch` the page makes, each answering what the
//! TS reads out of the response.
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`KeybindingsData::read`] | `GET /api/keybindings` (page.tsx:26) | [`Loaded`], or `HTTP <status>` / the `res.json()` or fetch error's message |
//! | [`KeybindingsData::write`] | `PUT /api/keybindings {data}` (page.tsx:71) | [`Reply`] |
//!
//! [`TransportKeybindingsData`] sends them through a [`Transport`] (the
//! in-process router, or a remote server);
//! [`crate::fixture::FixtureKeybindingsData`] answers from memory.

use std::sync::Arc;

use claudius_core::js_string;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value};

use crate::types::Loaded;

/// The `PUT`'s answer, as the page reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// `res.ok`.
    Ok,
    /// Not ok: `res.status` (the page shows `save failed: <status>`).
    Failed(u16),
    /// The fetch rejected: the TS doesn't catch it (`onSave`'s promise
    /// rejects; only its `finally` runs). Its message.
    Rejected(String),
}

/// The page's requests (see the module docs).
pub trait KeybindingsData: Send + Sync + 'static {
    fn read(&self) -> BoxFuture<'static, Result<Loaded, String>>;
    fn write(&self, data: &Value) -> BoxFuture<'static, Reply>;
}

/// Every request the trait's methods send, for the transport and the tests
/// that pin them.
pub mod request {
    use super::*;

    /// `fetch("/api/keybindings")`.
    pub fn read() -> Request {
        Request::get("/api/keybindings")
    }

    /// `PUT /api/keybindings`, `Content-Type: application/json`,
    /// `JSON.stringify({ data })` (page.tsx:71).
    pub fn write(data: &Value) -> Request {
        let mut body = Map::new();
        body.insert("data".into(), data.clone());
        Request::new("PUT", "/api/keybindings")
            .header("Content-Type", "application/json")
            .body(js_string::stringify(&Value::Object(body)))
    }
}

/// `await res.json()`: the body (one leading BOM dropped) through
/// `JSON.parse` (lone surrogates kept), or V8's `SyntaxError` message.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    js_string::parse(text)
}

/// The effect's read of `GET /api/keybindings` (page.tsx:28-30): `HTTP
/// <status>` when not ok, else the JSON as [`Loaded`].
pub fn read_loaded(res: &Response) -> Result<Loaded, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    Loaded::from_json(&res_json(res)?)
}

/// The `PUT`'s answer (page.tsx:76): ok, or its status.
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

/// [`KeybindingsData`] over a [`Transport`], its futures run on the
/// engine's runtime.
pub struct TransportKeybindingsData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportKeybindingsData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportKeybindingsData { transport, rt }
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
}

impl KeybindingsData for TransportKeybindingsData {
    fn read(&self) -> BoxFuture<'static, Result<Loaded, String>> {
        let res = self.send(request::read());
        async move { read_loaded(&res.await?) }.boxed()
    }

    fn write(&self, data: &Value) -> BoxFuture<'static, Reply> {
        let res = self.send(request::write(data));
        async move {
            match res.await {
                Ok(r) => read_reply(&r),
                Err(e) => Reply::Rejected(e),
            }
        }
        .boxed()
    }
}
