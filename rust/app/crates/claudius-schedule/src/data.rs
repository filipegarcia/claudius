//! What the Schedule page reads and does, as the [`ScheduleData`] trait:
//! one method per `fetch` (and the run's `EventSource`), each answering
//! what the TS reads out of the response.
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`ScheduleData::jobs`] | `GET /api/schedule` (page.tsx:110) | the jobs, or `HTTP <status>` / the thrown message |
//! | [`ScheduleData::runs`] | `GET /api/schedule/<id>/runs?limit=50` (page.tsx:152) | the runs; `None` when not ok or failed (ignored) |
//! | [`ScheduleData::loops`] | `GET /api/schedule/session-loops` (page.tsx:188) | the loops, or `HTTP <status>` / the message |
//! | [`ScheduleData::cancel_loop`] | `POST /api/schedule/session-loops/cancel {sessionId, loopId}` (page.tsx:230) | `res.ok` (a rejection is `false`) |
//! | [`ScheduleData::create`] | `POST /api/schedule {name, cron, prompt, cwd, model?, effort?}` (page.tsx:250) | [`Created`] |
//! | [`ScheduleData::patch`] | `PATCH /api/schedule/<id> {enabled}` (page.tsx:270) | `res.ok` (a rejection is `false`) |
//! | [`ScheduleData::delete`] | `DELETE /api/schedule/<id>` (page.tsx:280) | `res.ok` (a rejection is `false`) |
//! | [`ScheduleData::run_now`] | `POST /api/schedule/<id>/run-now` (page.tsx:288) | whether the fetch resolved |
//! | [`ScheduleData::stream`] | `EventSource /api/schedule/<id>/runs/<runId>/stream` (page.tsx:763) | the `message` events' data |
//!
//! [`TransportScheduleData`] sends them through a [`Transport`] (the
//! in-process router, or a remote server) and leaves the page on the wall
//! clock; [`crate::fixture::FixtureScheduleData`] answers from memory, at
//! its own fixed "now" ([`ScheduleData::fixed_now`]).
//!
//! U14c1: the native app's engine answers the schedule read-only while
//! another Claudius process runs the jobs (or with its scheduler off): the
//! jobs answer carries `x-claudius-scheduler: elsewhere | off`, which
//! [`ScheduleData::read_only`] reports ([`ReadOnly`]) for the page's note
//! and its disabled controls.

use std::sync::{Arc, Mutex};

use claudius_agent::js;
use claudius_transport::event_source::{EventSource, EventSourceEvent, EventSourceOptions};
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use futures::stream::BoxStream;
use serde_json::{Map, Value};

use claudius_core::scheduler::READ_ONLY_HEADER;

use crate::types::{Job, LoopItem, Run};

/// The new-job form's submit (page.tsx:460-467): `model` and `effort`
/// only when set (`|| undefined`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewJob {
    pub name: String,
    pub cron: String,
    pub prompt: String,
    pub cwd: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// `onCreate`'s read of its answer (page.tsx:255-260).
#[derive(Clone, Debug, PartialEq)]
pub enum Created {
    /// 2xx: the job as built.
    Ok(Box<Job>),
    /// Not ok: `e.error ?? HTTP <status>`, the header's error.
    Failed(String),
    /// The fetch rejected (the handler throws; the page shows nothing).
    Rejected(String),
}

/// U14c1: why the schedule is read-only here, from the jobs answer's
/// [`READ_ONLY_HEADER`] (`claudius-server`'s read-only schedule).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnly {
    /// Another Claudius process holds the scheduler's owner lock.
    Elsewhere,
    /// This app's scheduler is off (`CLAUDIUS_APP_SCHEDULER=0`).
    Off,
}

impl ReadOnly {
    /// The header's value: `elsewhere` / `off`, anything else not read-only.
    pub fn from_response(res: &Response) -> Option<ReadOnly> {
        match res.headers.get(READ_ONLY_HEADER)?.to_str().ok()? {
            "elsewhere" => Some(ReadOnly::Elsewhere),
            "off" => Some(ReadOnly::Off),
            _ => None,
        }
    }

    /// The page's note.
    pub fn note(self) -> &'static str {
        match self {
            ReadOnly::Elsewhere => {
                "Read-only: another Claudius process runs these jobs. Creating, editing and running them are off here until it quits."
            }
            ReadOnly::Off => {
                "Read-only: this app's scheduler is off (CLAUDIUS_APP_SCHEDULER=0). Creating, editing and running jobs are off here."
            }
        }
    }
}

/// The page's requests (see the module docs).
pub trait ScheduleData: Send + Sync + 'static {
    fn jobs(&self) -> BoxFuture<'static, Result<Vec<Job>, String>>;
    fn runs(&self, job_id: &str) -> BoxFuture<'static, Option<Vec<Run>>>;
    fn loops(&self) -> BoxFuture<'static, Result<Vec<LoopItem>, String>>;
    fn cancel_loop(&self, session_id: &str, loop_id: &str) -> BoxFuture<'static, bool>;
    fn create(&self, job: &NewJob) -> BoxFuture<'static, Created>;
    fn patch(&self, id: &str, patch: &Value) -> BoxFuture<'static, bool>;
    fn delete(&self, id: &str) -> BoxFuture<'static, bool>;
    fn run_now(&self, id: &str) -> BoxFuture<'static, bool>;
    /// The run's live stream: each `message` event's data, until the
    /// stream is dropped.
    fn stream(&self, job_id: &str, run_id: &str) -> BoxStream<'static, String>;
    /// The `Date.now()` the page reads when the data has its own: a
    /// fixture's fixed "now", so its demo reads the same at any hour.
    /// `None` (the transport): the wall clock.
    fn fixed_now(&self) -> Option<f64> {
        None
    }
    /// U14c1: whether the last jobs answer said the schedule is read-only
    /// here. `None` (a server, which runs or proxies it): it isn't.
    fn read_only(&self) -> Option<ReadOnly> {
        None
    }
}

/// Every request the trait's methods send, for the transport and the
/// tests that pin them.
pub mod request {
    use super::*;

    pub fn jobs() -> Request {
        Request::get("/api/schedule")
    }

    /// `` `/api/schedule/${activeId}/runs?limit=50` `` (the id as is, not
    /// encoded).
    pub fn runs(job_id: &str) -> Request {
        Request::get(format!("/api/schedule/{job_id}/runs?limit=50"))
    }

    pub fn loops() -> Request {
        Request::get("/api/schedule/session-loops")
    }

    /// `JSON.stringify({ sessionId, loopId })`.
    pub fn cancel_loop(session_id: &str, loop_id: &str) -> Request {
        let mut body = Map::new();
        body.insert("sessionId".into(), session_id.into());
        body.insert("loopId".into(), loop_id.into());
        Request::post("/api/schedule/session-loops/cancel")
            .header("Content-Type", "application/json")
            .body(js::stringify(&Value::Object(body)))
    }

    /// `JSON.stringify(input)`: `undefined` keys dropped.
    pub fn create(job: &NewJob) -> Request {
        let mut body = Map::new();
        body.insert("name".into(), job.name.clone().into());
        body.insert("cron".into(), job.cron.clone().into());
        body.insert("prompt".into(), job.prompt.clone().into());
        body.insert("cwd".into(), job.cwd.clone().into());
        if let Some(m) = &job.model {
            body.insert("model".into(), m.clone().into());
        }
        if let Some(e) = &job.effort {
            body.insert("effort".into(), e.clone().into());
        }
        Request::post("/api/schedule")
            .header("Content-Type", "application/json")
            .body(js::stringify(&Value::Object(body)))
    }

    pub fn patch(id: &str, patch: &Value) -> Request {
        Request::new("PATCH", format!("/api/schedule/{id}"))
            .header("Content-Type", "application/json")
            .body(js::stringify(patch))
    }

    pub fn delete(id: &str) -> Request {
        Request::new("DELETE", format!("/api/schedule/{id}"))
    }

    pub fn run_now(id: &str) -> Request {
        Request::post(format!("/api/schedule/{id}/run-now"))
    }

    /// The EventSource's URL.
    pub fn stream_url(job_id: &str, run_id: &str) -> String {
        format!("/api/schedule/{job_id}/runs/{run_id}/stream")
    }
}

/// `await res.json()`: the body (one leading BOM dropped) through
/// `JSON.parse`, or V8's `SyntaxError` message.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    js::json_parse(text)
}

/// `TypeError: Cannot read properties of <v> (reading '<key>')`'s message.
fn cannot_read(v: Option<&Value>, key: &str) -> String {
    let what = if matches!(v, Some(Value::Null)) {
        "null"
    } else {
        "undefined"
    };
    format!("Cannot read properties of {what} (reading '{key}')")
}

/// The jobs fetch's read (page.tsx:111-120): `HTTP <status>` when not
/// ok, else `data.jobs`. A body without a `jobs` array throws reading
/// `data.jobs[0]` (`setJobs` takes it first), which the `.catch` shows.
pub fn read_jobs(res: &Response) -> Result<Vec<Job>, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    let v = res_json(res)?;
    if v.is_null() {
        return Err(cannot_read(Some(&Value::Null), "jobs"));
    }
    match v.get("jobs") {
        Some(Value::Array(a)) => Ok(a.iter().map(Job::from_json).collect()),
        other => Err(cannot_read(other, "0")),
    }
}

/// The runs fetch's read (page.tsx:153-158): `null` when not ok (nothing
/// changes), else `d.runs` (a body without an array is taken as none).
pub fn read_runs(res: &Response) -> Option<Vec<Run>> {
    if !res.ok() {
        return None;
    }
    let v = res_json(res).ok()?;
    Some(
        v.get("runs")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(Run::from_json).collect())
            .unwrap_or_default(),
    )
}

/// The loops poll's read (page.tsx:189-192).
pub fn read_loops(res: &Response) -> Result<Vec<LoopItem>, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    let v = res_json(res)?;
    if v.is_null() {
        return Err(cannot_read(Some(&Value::Null), "loops"));
    }
    match v.get("loops") {
        Some(Value::Array(a)) => Ok(a.iter().map(LoopItem::from_json).collect()),
        other => Err(cannot_read(other, "filter")),
    }
}

/// `onCreate`'s read (page.tsx:255-260).
pub fn read_created(res: &Response) -> Created {
    if !res.ok() {
        let error = res_json(res).ok().and_then(|v| match v.get("error") {
            None | Some(Value::Null) => None,
            e => Some(js::to_string(e)),
        });
        return Created::Failed(error.unwrap_or_else(|| format!("HTTP {}", res.status)));
    }
    match res_json(res) {
        Ok(v) => Created::Ok(Box::new(Job::from_json(&v))),
        Err(e) => Created::Rejected(e),
    }
}

/// A rejected fetch's `err.message`: the transport's page text without its
/// `TypeError: `.
pub fn rejection_message(page_text: &str) -> String {
    page_text
        .strip_prefix("TypeError: ")
        .unwrap_or(page_text)
        .to_owned()
}

/// [`ScheduleData`] over a [`Transport`], its futures run on the engine's
/// runtime.
pub struct TransportScheduleData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
    /// What the last jobs answer said ([`ScheduleData::read_only`]).
    read_only: Arc<Mutex<Option<ReadOnly>>>,
}

impl TransportScheduleData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportScheduleData {
            transport,
            rt,
            read_only: Arc::default(),
        }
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

    fn ok(&self, req: Request) -> BoxFuture<'static, bool> {
        let res = self.send(req);
        async move { res.await.is_ok_and(|r| r.ok()) }.boxed()
    }
}

impl ScheduleData for TransportScheduleData {
    fn jobs(&self) -> BoxFuture<'static, Result<Vec<Job>, String>> {
        let res = self.send(request::jobs());
        let read_only = self.read_only.clone();
        async move {
            let res = res.await?;
            *read_only.lock().unwrap_or_else(|e| e.into_inner()) = ReadOnly::from_response(&res);
            read_jobs(&res)
        }
        .boxed()
    }

    fn read_only(&self) -> Option<ReadOnly> {
        *self.read_only.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn runs(&self, job_id: &str) -> BoxFuture<'static, Option<Vec<Run>>> {
        let res = self.send(request::runs(job_id));
        async move { read_runs(&res.await.ok()?) }.boxed()
    }

    fn loops(&self) -> BoxFuture<'static, Result<Vec<LoopItem>, String>> {
        let res = self.send(request::loops());
        async move { read_loops(&res.await?) }.boxed()
    }

    fn cancel_loop(&self, session_id: &str, loop_id: &str) -> BoxFuture<'static, bool> {
        self.ok(request::cancel_loop(session_id, loop_id))
    }

    fn create(&self, job: &NewJob) -> BoxFuture<'static, Created> {
        let res = self.send(request::create(job));
        async move {
            match res.await {
                Ok(r) => read_created(&r),
                Err(e) => Created::Rejected(e),
            }
        }
        .boxed()
    }

    fn patch(&self, id: &str, patch: &Value) -> BoxFuture<'static, bool> {
        self.ok(request::patch(id, patch))
    }

    fn delete(&self, id: &str) -> BoxFuture<'static, bool> {
        self.ok(request::delete(id))
    }

    fn run_now(&self, id: &str) -> BoxFuture<'static, bool> {
        let res = self.send(request::run_now(id));
        async move { res.await.is_ok() }.boxed()
    }

    fn stream(&self, job_id: &str, run_id: &str) -> BoxStream<'static, String> {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let transport = self.transport.clone();
        let url = request::stream_url(job_id, run_id);
        // The source lives on the runtime; dropping the receiver ends it at
        // the next event (`es.close()`).
        self.rt.spawn(async move {
            let mut es = EventSource::open(transport, url, EventSourceOptions::default());
            while let Some(ev) = es.recv().await {
                if let EventSourceEvent::Message {
                    data, event_type, ..
                } = ev
                    && event_type == "message"
                    && tx.unbounded_send(data).is_err()
                {
                    break;
                }
                if tx.is_closed() {
                    break;
                }
            }
            es.close();
        });
        Box::pin(rx)
    }
}
