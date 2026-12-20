//! What the Cost page reads and does, as the [`CostData`] trait: one method
//! per `fetch` the page and the components it mounts make, each answering
//! what the TS reads out of the response, or the error text it shows.
//!
//! | Method | Request | TS |
//! |---|---|---|
//! | [`CostData::cost`] | `GET /api/cost[?cwd=]` | `useCost` |
//! | [`CostData::loops`] | `GET /api/cost/loops[?cwd=]` | `LoopsBreakdown` |
//! | [`CostData::price_status`] | `GET /api/cost/refresh-prices` | page.tsx `loadPriceStatus` |
//! | [`CostData::refresh_prices`] | `POST /api/cost/refresh-prices` | page.tsx `refreshPrices` |
//! | [`CostData::limits`] | `GET /api/limits?cwd=` | `useLimits` |
//! | [`CostData::save_limits`] | `PUT /api/limits?cwd=` `{projectDailyUsd, sessionUsd, maxWebSearches, maxSubagents}` | `useLimits.save` |
//!
//! The error texts are what the page shows: `HTTP <status>` for a non-ok
//! answer, the rejected fetch's `err.message` (`Failed to fetch`, `network
//! error`), or `JSON.parse`'s message for a body that isn't JSON.
//! [`TransportCostData`] sends them through a [`Transport`] (the in-process
//! router, or a remote server); [`crate::fixture::FixtureCostData`] answers
//! from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_transport::{Request, Response, Transport, TransportError};
use futures::future::{BoxFuture, FutureExt as _};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::types::{CostReport, LimitsInput, LimitsState, LoopRow, PricingStatus};

/// What `useLimits.save` resolves to.
#[derive(Clone, Debug, PartialEq)]
pub enum Saved {
    /// A non-ok answer: `false`, the state kept.
    NotOk,
    /// An ok answer: its body is the new state (`null` is none), `true`.
    Ok(Option<LimitsState>),
}

/// An answer: the value, or the error text the page shows.
pub type CostFuture<T> = BoxFuture<'static, Result<T, String>>;

/// The Cost page's requests (see the module docs).
pub trait CostData: Send + Sync + 'static {
    /// `useCost(cwd)`'s fetch: the report, or the hook's `error`.
    fn cost(&self, cwd: &str) -> CostFuture<CostReport>;
    /// LoopsBreakdown's fetch: `d.loops` (none when the answer has none),
    /// or its `error`.
    fn loops(&self, cwd: &str) -> CostFuture<Option<Vec<LoopRow>>>;
    /// `loadPriceStatus`: none for a non-ok answer, a failed fetch or a
    /// falsy body (all ignored).
    fn price_status(&self) -> BoxFuture<'static, Option<PricingStatus>>;
    /// `refreshPrices`' POST: the result body whatever the status, or the
    /// rejection's message (a failed fetch, a body that isn't JSON).
    fn refresh_prices(&self) -> CostFuture<Value>;
    /// `useLimits(cwd)`'s fetch: the state (none for a `null` body), or the
    /// hook's `error`.
    fn limits(&self, cwd: &str) -> CostFuture<Option<LimitsState>>;
    /// `useLimits.save`; `Err` when the request or the body's read rejects.
    fn save_limits(&self, cwd: &str, limits: LimitsInput) -> CostFuture<Saved>;
}

// ---- the requests, as the TS builds them ----------------------------------

/// `encodeURIComponent(cwd)` (a lone surrogate can't reach here: Rust
/// strings hold none).
fn enc(cwd: &str) -> String {
    claudius_core::js_string::encode_uri_component(cwd).unwrap_or_default()
}

/// `cwd ? \`?cwd=${encodeURIComponent(cwd)}\` : ""`.
fn cwd_query(cwd: &str) -> String {
    if cwd.is_empty() {
        String::new()
    } else {
        format!("?cwd={}", enc(cwd))
    }
}

/// Every request the trait's methods send, for the transport and the
/// tests that pin them.
pub mod request {
    use super::*;

    pub const REFRESH_PRICES: &str = "/api/cost/refresh-prices";

    pub fn cost(cwd: &str) -> Request {
        Request::get(format!("/api/cost{}", cwd_query(cwd)))
    }
    pub fn loops(cwd: &str) -> Request {
        Request::get(format!("/api/cost/loops{}", cwd_query(cwd)))
    }
    pub fn price_status() -> Request {
        Request::get(REFRESH_PRICES)
    }
    pub fn refresh_prices() -> Request {
        Request::post(REFRESH_PRICES)
    }
    /// `/api/limits?cwd=${encodeURIComponent(cwd)}` (an empty cwd too).
    pub fn limits_url(cwd: &str) -> String {
        format!("/api/limits?cwd={}", enc(cwd))
    }
    pub fn limits(cwd: &str) -> Request {
        Request::get(limits_url(cwd))
    }
    pub fn save_limits(cwd: &str, limits: LimitsInput) -> Request {
        Request::new("PUT", limits_url(cwd))
            .header("Content-Type", "application/json")
            .body(limits.to_json())
    }
}

// ---- reading the answers, as the TS does ----------------------------------

/// `err.message` of a rejected fetch (`TypeError: Failed to fetch` is the
/// error's text; its message drops the name).
pub fn rejection_message(e: &TransportError) -> String {
    let text = e.page_text();
    text.strip_prefix("TypeError: ").unwrap_or(text).to_owned()
}

/// `await res.json()`: the value, or `JSON.parse`'s message (V8's).
pub fn parse_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    js::json_parse(text.strip_prefix('\u{feff}').unwrap_or(&text))
}

fn typed<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// `if (!res.ok) throw new Error(\`HTTP ${res.status}\`)`.
pub fn ok_or_http(res: &Response) -> Result<(), String> {
    if res.ok() {
        Ok(())
    } else {
        Err(format!("HTTP {}", res.status))
    }
}

/// useCost's read of an answer.
pub fn read_cost(res: &Response) -> Result<CostReport, String> {
    ok_or_http(res)?;
    typed(parse_json(res)?)
}

/// LoopsBreakdown's read: `d.loops`.
pub fn read_loops(res: &Response) -> Result<Option<Vec<LoopRow>>, String> {
    ok_or_http(res)?;
    match parse_json(res)?.get("loops") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => typed(v.clone()).map(Some),
    }
}

/// `r.ok ? r.json() : null`, then `if (s) setPriceStatus(s)`.
pub fn read_price_status(res: &Response) -> Option<PricingStatus> {
    if !res.ok() {
        return None;
    }
    let v = parse_json(res).ok()?;
    if !js::truthy(&v) {
        return None;
    }
    typed(v).ok()
}

/// useLimits' read: the state (`null` is none).
pub fn read_limits(res: &Response) -> Result<Option<LimitsState>, String> {
    ok_or_http(res)?;
    match parse_json(res)? {
        Value::Null => Ok(None),
        v => typed(v).map(Some),
    }
}

/// `useLimits.save`'s read (CC 2.1.327, `7f30ba2a`): a non-ok answer surfaces
/// its JSON `error` string (else `HTTP <status>`), else the body as the new
/// state.
pub fn read_saved(res: &Response) -> Result<Saved, String> {
    if !res.ok() {
        let msg = parse_json(res)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| format!("HTTP {}", res.status));
        return Err(msg);
    }
    match parse_json(res)? {
        Value::Null => Ok(Saved::Ok(None)),
        v => typed(v).map(|s| Saved::Ok(Some(s))),
    }
}

/// `refreshPrices`' read of the POST's result: `Ok(message)` when
/// `result.ok`, else `Err(result.reason ?? "Refresh failed")`; a `null`
/// result throws reading `.ok`, which the page's `.catch` shows.
pub fn refresh_outcome(result: &Value) -> Result<String, String> {
    if result.is_null() {
        return Err("Cannot read properties of null (reading 'ok')".into());
    }
    if result.get("ok").is_some_and(js::truthy) {
        return Ok(format!(
            "Updated {} prices",
            js::to_string(result.get("models"))
        ));
    }
    Err(match result.get("reason") {
        None | Some(Value::Null) => "Refresh failed".into(),
        Some(v) => js::to_string(Some(v)),
    })
}

// ---- over a transport -----------------------------------------------------

/// [`CostData`] through a [`Transport`]: the requests the TS sends, answered
/// by the engine's ported routes. The futures run on `rt` (the engine's
/// runtime); the caller may poll them anywhere.
pub struct TransportCostData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportCostData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportCostData { transport, rt }
    }

    /// Sends `req` on the runtime, then reads the answer with `read`; a
    /// rejection is its `err.message`.
    fn send<T: Send + 'static>(
        &self,
        req: Request,
        read: impl FnOnce(&Response) -> Result<T, String> + Send + 'static,
    ) -> CostFuture<T> {
        let t = self.transport.clone();
        let task = self.rt.spawn(async move { t.fetch(req).await });
        async move {
            let res = task
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| rejection_message(&e))?;
            read(&res)
        }
        .boxed()
    }
}

impl CostData for TransportCostData {
    fn cost(&self, cwd: &str) -> CostFuture<CostReport> {
        self.send(request::cost(cwd), read_cost)
    }

    fn loops(&self, cwd: &str) -> CostFuture<Option<Vec<LoopRow>>> {
        self.send(request::loops(cwd), read_loops)
    }

    fn price_status(&self) -> BoxFuture<'static, Option<PricingStatus>> {
        let fut = self.send(request::price_status(), |r| Ok(read_price_status(r)));
        async move { fut.await.ok().flatten() }.boxed()
    }

    fn refresh_prices(&self) -> CostFuture<Value> {
        self.send(request::refresh_prices(), parse_json)
    }

    fn limits(&self, cwd: &str) -> CostFuture<Option<LimitsState>> {
        self.send(request::limits(cwd), read_limits)
    }

    fn save_limits(&self, cwd: &str, limits: LimitsInput) -> CostFuture<Saved> {
        self.send(request::save_limits(cwd, limits), read_saved)
    }
}
