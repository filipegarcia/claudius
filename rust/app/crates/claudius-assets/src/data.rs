//! What the Assets page reads and does, as the [`AssetsData`] trait: one
//! method per `fetch` of the page (`lib/client/useAssets.ts`, and the
//! `<img src>` of FileGrid / FileDetail), each answering what the page
//! reads out of the response.
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`AssetsData::list`] | `GET /api/assets?scope&type&q&limit[&cwd][&backfill]` (useAssets.ts:41) | the page, or `HTTP <status>` / the `res.json()` or fetch error's message |
//! | [`AssetsData::more`] | `GET /api/assets?…&cursor` (:76) | the page; `None` when not ok, or rejected |
//! | [`AssetsData::uses`] | `GET /api/assets/<hash>/uses?cwd` (:85) | the uses, `[]` when not ok; `None` when rejected |
//! | [`AssetsData::delete`] | `DELETE /api/assets/<hash>?cwd` (:93) | `res.ok` (a rejection is `false`) |
//! | [`AssetsData::image`] | `GET /api/assets/<hash>?cwd` (the `<img src>`) | the bytes and their `Content-Type`; `None` when not ok, or rejected |
//!
//! [`TransportAssetsData`] sends them through a [`Transport`] (the
//! in-process router, or a remote server);
//! [`crate::fixture::FixtureAssetsData`] answers from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::Value;

use crate::page::{ListQuery, Listing};
use crate::types::{AssetRow, UseRow, encode_uri_component};

/// The page's requests (see the module docs).
pub trait AssetsData: Send + Sync + 'static {
    fn list(&self, query: &ListQuery) -> BoxFuture<'static, Result<Listing, String>>;
    fn more(&self, query: &ListQuery) -> BoxFuture<'static, Option<Listing>>;
    fn uses(&self, cwd: &str, hash: &str) -> BoxFuture<'static, Option<Vec<UseRow>>>;
    fn delete(&self, cwd: &str, hash: &str) -> BoxFuture<'static, bool>;
    fn image(&self, cwd: &str, hash: &str) -> BoxFuture<'static, Option<(Vec<u8>, String)>>;
}

/// Every request the trait's methods send, for the transport and the tests
/// that pin them.
pub mod request {
    use super::*;

    /// The main read or Load more: `` fetch(`/api/assets?${params}`) ``.
    pub fn list(query: &ListQuery) -> Request {
        Request::get(query.url())
    }

    /// `` fetch(`/api/assets/${encodeURIComponent(hash)}/uses?cwd=${encodeURIComponent(cwd)}`) ``.
    pub fn uses(cwd: &str, hash: &str) -> Request {
        Request::get(format!(
            "/api/assets/{}/uses?cwd={}",
            encode_uri_component(hash),
            encode_uri_component(cwd)
        ))
    }

    /// `DELETE /api/assets/${encodeURIComponent(hash)}?cwd=…`.
    pub fn delete(cwd: &str, hash: &str) -> Request {
        Request::new(
            "DELETE",
            format!(
                "/api/assets/{}?cwd={}",
                encode_uri_component(hash),
                encode_uri_component(cwd)
            ),
        )
    }

    /// The `<img src>`: `/api/assets/${hash}?cwd=${encodeURIComponent(cwd)}`.
    /// The hash is encoded here too (the TS writes it raw; the server's
    /// hashes are hex, so the URL is the same).
    pub fn image(cwd: &str, hash: &str) -> Request {
        Request::get(format!(
            "/api/assets/{}?cwd={}",
            encode_uri_component(hash),
            encode_uri_component(cwd)
        ))
    }
}

/// `await res.json()`: the body (one leading BOM dropped) through
/// `JSON.parse`, or V8's `SyntaxError` message.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    js::json_parse(text)
}

/// `{ items, nextCursor }`: the rows (none when `items` isn't an array)
/// and the cursor (`nextCursor != null` when it is a number).
pub fn listing(v: &Value) -> Listing {
    let items = v
        .get("items")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(AssetRow::from_json).collect())
        .unwrap_or_default();
    (items, v.get("nextCursor").and_then(Value::as_f64))
}

/// The main read (useAssets.ts:42-50): `HTTP <status>` when not ok, else
/// the JSON's page.
pub fn read_list(res: &Response) -> Result<Listing, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    Ok(listing(&res_json(res)?))
}

/// Load more (useAssets.ts:77-79): nothing when not ok or the JSON fails.
pub fn read_more(res: &Response) -> Option<Listing> {
    if !res.ok() {
        return None;
    }
    res_json(res).ok().map(|v| listing(&v))
}

/// `fetchUses` (useAssets.ts:85-89): `[]` when not ok; `d.uses` (`None`,
/// "Loading…", when it isn't an array, or the JSON fails).
pub fn read_uses(res: &Response) -> Option<Vec<UseRow>> {
    if !res.ok() {
        return Some(Vec::new());
    }
    let v = res_json(res).ok()?;
    v.get("uses")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(UseRow::from_json).collect())
}

/// The `<img>`'s bytes and type, when the answer is ok.
pub fn read_image(res: &Response) -> Option<(Vec<u8>, String)> {
    if !res.ok() {
        return None;
    }
    let ty = res
        .headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    Some((res.body.to_vec(), ty))
}

/// A rejected fetch's `err.message`: the transport's page text without its
/// `TypeError: ` (`String(err)` has it, `err.message` doesn't).
pub fn rejection_message(page_text: &str) -> String {
    page_text
        .strip_prefix("TypeError: ")
        .unwrap_or(page_text)
        .to_owned()
}

/// [`AssetsData`] over a [`Transport`], its futures run on the engine's
/// runtime.
pub struct TransportAssetsData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportAssetsData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportAssetsData { transport, rt }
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

impl AssetsData for TransportAssetsData {
    fn list(&self, query: &ListQuery) -> BoxFuture<'static, Result<Listing, String>> {
        let res = self.send(request::list(query));
        async move { read_list(&res.await?) }.boxed()
    }

    fn more(&self, query: &ListQuery) -> BoxFuture<'static, Option<Listing>> {
        let res = self.send(request::list(query));
        async move { read_more(&res.await.ok()?) }.boxed()
    }

    fn uses(&self, cwd: &str, hash: &str) -> BoxFuture<'static, Option<Vec<UseRow>>> {
        let res = self.send(request::uses(cwd, hash));
        async move { read_uses(&res.await.ok()?) }.boxed()
    }

    fn delete(&self, cwd: &str, hash: &str) -> BoxFuture<'static, bool> {
        let res = self.send(request::delete(cwd, hash));
        async move { res.await.is_ok_and(|r| r.ok()) }.boxed()
    }

    fn image(&self, cwd: &str, hash: &str) -> BoxFuture<'static, Option<(Vec<u8>, String)>> {
        let res = self.send(request::image(cwd, hash));
        async move { read_image(&res.await.ok()?) }.boxed()
    }
}
