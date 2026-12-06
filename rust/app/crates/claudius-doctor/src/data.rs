//! What the Doctor page reads and does, as the [`DoctorData`] trait: one
//! method per `fetch` in `app/doctor/page.tsx`, each answering what the TS
//! reads out of the response, or the error text it shows.
//!
//! | Method | Request | TS |
//! |---|---|---|
//! | [`DoctorData::report`] | `GET /api/doctor` | the `[refetchTrigger]` effect |
//! | [`DoctorData::fix`] | `POST /api/doctor/fix` `{id}` | `fixCheck` |
//!
//! The error texts are what the page shows: `HTTP <status>` (the report's
//! non-ok answer; the fix's when its body has no `error`), the fix body's
//! `error`, the rejected fetch's `err.message` (`Failed to fetch`), or
//! `JSON.parse`'s message for a body that isn't JSON.
//! [`TransportDoctorData`] sends them through a [`Transport`];
//! [`crate::fixture::FixtureDoctorData`] answers from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_cost::data::{parse_json, rejection_message};
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value};

use crate::types::Report;

/// An answer: the value, or the error text the page shows.
pub type DoctorFuture<T> = BoxFuture<'static, Result<T, String>>;

/// The Doctor page's requests (see the module docs).
pub trait DoctorData: Send + Sync + 'static {
    /// The report (none for a falsy body: `report && …` draws nothing), or
    /// `error`.
    fn report(&self) -> DoctorFuture<Option<Report>>;
    /// `fixCheck(id)`'s POST: `Ok` when the page re-runs the checks, else
    /// the `fixError` it shows after "Fix failed: ".
    fn fix(&self, id: &str) -> DoctorFuture<()>;
}

// ---- the requests, as the TS builds them ----------------------------------

/// Every request the trait's methods send.
pub mod request {
    use super::*;

    pub const REPORT: &str = "/api/doctor";
    pub const FIX: &str = "/api/doctor/fix";

    pub fn report() -> Request {
        Request::get(REPORT)
    }

    /// `{ method: "POST", headers: { "Content-Type": "application/json" },
    /// body: JSON.stringify({ id }) }`.
    pub fn fix(id: &str) -> Request {
        let mut body = Map::new();
        body.insert("id".into(), id.into());
        Request::post(FIX)
            .header("Content-Type", "application/json")
            .body(js::stringify(&Value::Object(body)))
    }
}

// ---- reading the answers, as the TS does ----------------------------------

/// The effect's read: `if (!res.ok) throw new Error(\`HTTP ${res.status}\`)`,
/// then `(await res.json()) as Report`.
pub fn read_report(res: &Response) -> Result<Option<Report>, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    let v = parse_json(res)?;
    Ok(js::truthy(&v).then(|| Report::from_value(&v)))
}

/// `data.<key>` as JS reads it: `Err` (the TypeError's message) on `null`,
/// none on a missing key or a primitive.
fn member<'a>(v: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    match v {
        Value::Null => Err(format!("Cannot read properties of null (reading '{key}')")),
        Value::Object(m) => Ok(m.get(key)),
        _ => Ok(None),
    }
}

/// `fixCheck`'s read: `const data = await res.json()` (whatever the
/// status), then `if (!res.ok || !data.ok) throw new Error(data.error ??
/// \`HTTP ${res.status}\`)`.
pub fn read_fix(res: &Response) -> Result<(), String> {
    let data = parse_json(res)?;
    // `!res.ok ||` short-circuits: a non-ok answer never reads `data.ok`.
    if res.ok() && member(&data, "ok")?.is_some_and(js::truthy) {
        return Ok(());
    }
    Err(match member(&data, "error")? {
        None | Some(Value::Null) => format!("HTTP {}", res.status),
        // `new Error(x).message` is `String(x)`.
        Some(e) => js::to_string(Some(e)),
    })
}

// ---- over a transport -----------------------------------------------------

/// [`DoctorData`] through a [`Transport`]: the requests the TS sends,
/// answered by the engine's ported routes. The futures run on `rt` (the
/// engine's runtime); the caller may poll them anywhere.
pub struct TransportDoctorData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportDoctorData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportDoctorData { transport, rt }
    }

    /// Sends `req` on the runtime, then reads the answer with `read`; a
    /// rejection is its `err.message`.
    fn send<T: Send + 'static>(
        &self,
        req: Request,
        read: impl FnOnce(&Response) -> Result<T, String> + Send + 'static,
    ) -> DoctorFuture<T> {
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

impl DoctorData for TransportDoctorData {
    fn report(&self) -> DoctorFuture<Option<Report>> {
        self.send(request::report(), read_report)
    }

    fn fix(&self, id: &str) -> DoctorFuture<()> {
        self.send(request::fix(id), read_fix)
    }
}
