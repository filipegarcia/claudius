//! `/api/schedule/**` (G07b): ports of `app/api/schedule/route.ts` (GET,
//! POST), `[id]/route.ts` (GET, PATCH, DELETE), `[id]/run-now/route.ts`
//! (POST) and `[id]/runs/route.ts` (GET), over the process-wide
//! [`claudius_core::scheduler`] and its store.
//!
//! **One scheduler.** These routes are where a job is armed, re-armed,
//! disarmed and run, so they have to reach the scheduler that is running.
//! Rust answers them whenever it runs the scheduler itself
//! ([`scheduler::enabled`], on unless `--no-scheduler` /
//! `CLAUDIUS_SCHEDULER=0`), which is the default since G07d: the Next behind
//! the front door is started with `CLAUDIUS_RUST_SCHEDULER=1` and boots no
//! scheduler of its own. With the scheduler off, each request goes to Next
//! unchanged (or, without a Next, gets the proxy's 404). Answered here while
//! Next's scheduler runs instead, a create would save a job no timer fires,
//! an edit would leave Next's timer on the old cron (and an enabled-again
//! job with none), a run-now would run beside Next's run of the same job
//! instead of being `skipped`, and every run would read `attached: false`.
//! The run's live stream follows the same switch ([`crate::schedule_live`],
//! G07c).
//!
//! **The read-only schedule** (U14c1). The native app's engine has no Next
//! to proxy to ([`AppState::schedule_local`]): while it doesn't run the
//! jobs (its scheduler is off, or another Claudius process holds the
//! scheduler's owner lock, [`claudius_core::scheduler_lock`]), the reads
//! still answer here from the store and every mutation and run-now is 409
//! `{error: "scheduler runs in another Claudius process"}`, marked with
//! [`scheduler::READ_ONLY_HEADER`] ([`read_only`]). A server that runs the
//! scheduler but doesn't hold the lock answers as before, arming nothing at
//! boot (the holder runs the jobs).
//!
//! * `GET /api/schedule`: `{jobs}` as stored (a store that doesn't read is
//!   Next's empty 500).
//! * `POST /api/schedule {name, cron, prompt, model?, effort?, cwd?,
//!   enabled?}`: in this order, a blank or nullish `name` is 400 `name
//!   required`, a falsy `cron` `cron required`, a blank or nullish `prompt`
//!   `prompt required` (a `name` or `prompt` that isn't a string, or a truthy
//!   `cron` that isn't one, throws), then `validateCron`'s error, then
//!   `unknown effort` for an `effort` that isn't a known level or an explicit
//!   clear (`null` / `""`), then `unknown cwd` unless the cwd is a registered
//!   one (no string: the first trusted root). The job (`id`, the trimmed
//!   `name`, the trimmed `cron`, the raw `prompt`, a truthy `model` as given,
//!   the `effort` when one was picked, `cwd`, `enabled` unless it's `false`,
//!   `createdAt` and `updatedAt`) is saved and, when enabled, armed; the 201
//!   body is the job as built, without the `nextRunAt` arming wrote.
//! * `GET /api/schedule/:id`: the job, or 404 `not found`.
//! * `PATCH /api/schedule/:id`: `updatedAt`, then each known field of the
//!   right type (a `cron` validated, `model: null` or `""` dropping it, an
//!   `effort` validated as POST's with `null` / `""` dropping it, a `cwd`
//!   resolved like POST's), merged into the job as stored; 404 when there's
//!   no such job (after the 400s). A patch that sets `cwd` or `enabled`
//!   also clears `lastSkipReason` / `lastSkipAt`: what the next fire will do
//!   has changed, so the Schedule page's "last run didn't start" banner no
//!   longer applies (CC 2.1.302). The result is armed if enabled (truthy),
//!   else disarmed.
//! * `DELETE /api/schedule/:id`: disarm, then delete the job and its run
//!   files: `{ok: true}`, or 404.
//! * `POST /api/schedule/:id/run-now`: run the job now (enabled or not, no
//!   re-arm) and answer 202 `{runId}` once the run has ended, or 404. The
//!   run is its own task, so a client that leaves doesn't cut it short (TS's
//!   promise runs on).
//! * `GET /api/schedule/:id/runs?limit=`: the newest `Number(limit || "50")
//!   || 50` runs (`slice(-limit)`), each `running` one with `attached` (a
//!   client has its live stream open); a `null` run line in the window
//!   throws.
//!
//! Each route boots the scheduler first, as the TS ones do; `main` already
//! has, so it's a no-op. Bodies are bare `await req.json()`s read as
//! `JSON.parse` reads them: a number literal past f64 is Infinity, a
//! truthy non-string for the checks and `null` where it is stored (as
//! `JSON.stringify` writes it).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, Request, State};
use axum::handler::Handler;
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use claudius_agent::js;
use claudius_core::schedule_form::{ScheduleEffort, parse_schedule_effort};
use claudius_core::scheduler::{self, Scheduler};
use claudius_core::scheduler_store::{JobPatch, JsValue, StoreError};
use claudius_core::{cron, js_num, js_string, log, now_ms, trusted_cwd};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::body::{JsonBody, thrown};
use crate::session_transcript::search_param;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/schedule", get(owned(list)).post(owned(create)))
        .route(
            "/api/schedule/{id}",
            get(owned(job_get))
                .patch(owned(job_patch))
                .delete(owned(job_delete)),
        )
        .route("/api/schedule/{id}/run-now", post(owned(run_now)))
        .route("/api/schedule/{id}/runs", get(owned(runs)))
}

type Answer = Pin<Box<dyn Future<Output = Response> + Send>>;

/// U14c1: the 409 a read-only `/api/schedule/**` answers a mutation with.
pub const READ_ONLY_ERROR: &str = "scheduler runs in another Claudius process";

/// `h` when this process runs the scheduler; otherwise the request goes to
/// Next unchanged (see the module doc), or, on an engine that answers the
/// schedule itself ([`AppState::schedule_local`]), [`read_only`].
pub(crate) fn owned<H, T>(
    h: H,
) -> impl Fn(State<AppState>, Request) -> Answer + Clone + Send + Sync + 'static
where
    H: Handler<T, AppState>,
    T: 'static,
{
    move |State(app): State<AppState>, req: Request| -> Answer {
        let h = h.clone();
        Box::pin(async move {
            if app.schedule_local && scheduler::enabled() {
                scheduler::scheduler().started().await;
            }
            if app.schedule_local && !runs_jobs_here() {
                return read_only(h, app, req).await;
            }
            if !scheduler::enabled() {
                return crate::proxy::handler(State(app), req).await;
            }
            h.call(req, app).await
        })
    }
}

/// Whether this process runs the scheduled jobs: its scheduler is on and
/// holds the owner lock (or is forced to run them).
pub fn runs_jobs_here() -> bool {
    scheduler::enabled() && scheduler::scheduler().runs_jobs()
}

/// U14c1, the read-only schedule: an engine whose scheduler is off, or runs
/// in another Claudius process, still answers the reads (`GET`: the jobs,
/// a job, its runs, a run's stream) from the store, without arming
/// anything; a mutation or a run-now is 409 [`READ_ONLY_ERROR`]. Each
/// answer carries [`scheduler::READ_ONLY_HEADER`] (`off` when the scheduler
/// is off here, `elsewhere` when another process holds the lock), so the
/// page can say so and turn its controls off. A read that boots the
/// scheduler and so wins the lock is answered as the owner, without it.
async fn read_only<H, T>(h: H, app: AppState, req: Request) -> Response
where
    H: Handler<T, AppState>,
    T: 'static,
{
    let marked = |mut res: Response| {
        let why = if scheduler::enabled() {
            "elsewhere"
        } else {
            "off"
        };
        res.headers_mut().insert(
            scheduler::READ_ONLY_HEADER,
            header::HeaderValue::from_static(why),
        );
        res
    };
    if !matches!(req.method(), &Method::GET | &Method::HEAD) {
        return marked(error(StatusCode::CONFLICT, READ_ONLY_ERROR));
    }
    let res = h.call(req, app).await;
    if runs_jobs_here() { res } else { marked(res) }
}

/// `NextResponse.json(body, {status})`.
pub(crate) fn json_text(status: StatusCode, body: &Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        js_string::stringify(body),
    )
        .into_response()
}

fn error(status: StatusCode, msg: &str) -> Response {
    json_text(status, &json!({"error": msg}))
}

fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "not found")
}

/// Where the TS handler throws: Next's empty 500, with what it threw logged.
pub(crate) fn threw(route: &str, what: &dyn std::fmt::Display) -> Response {
    tracing::error!(target: log::API, "[api/{route}] {what}");
    thrown()
}

/// A store call that threw.
fn failed(route: &str, e: &StoreError) -> Response {
    threw(route, e)
}

/// CC 2.1.328: `JobsFileShapeError` is returned as JSON 500 `{error}` on
/// `GET/POST /api/schedule` so the Schedule page can show the reason instead
/// of Next's empty 500.
fn failed_or_shape(route: &str, e: &StoreError) -> Response {
    if e.is_jobs_file_shape() {
        return error(StatusCode::INTERNAL_SERVER_ERROR, &e.message());
    }
    failed(route, e)
}

/// `await scheduler.boot()` for `GET/POST /api/schedule`, returning a JSON 500
/// for `JobsFileShapeError` (CC 2.1.328) and Next's empty 500 for other errors.
fn boot_or_shape(route: &str) -> Result<&'static Arc<Scheduler>, Box<Response>> {
    let sched = scheduler::scheduler();
    // U14c1: the engine's read-only schedule with the scheduler off reads
    // the store without arming it.
    if !scheduler::enabled() {
        return Ok(sched);
    }
    match sched.boot() {
        Ok(()) => Ok(sched),
        Err(e) => Err(Box::new(failed_or_shape(route, &e))),
    }
}

/// `await scheduler.boot()`: `None` where it threw (logged; the empty 500).
fn boot(route: &str) -> Option<&'static Arc<Scheduler>> {
    let sched = scheduler::scheduler();
    if !scheduler::enabled() {
        return Some(sched);
    }
    match sched.boot() {
        Ok(()) => Some(sched),
        Err(e) => {
            failed(route, &e);
            None
        }
    }
}

/// Stands in for Infinity (a number literal past f64) where only its type
/// or truthiness is read: a truthy number.
const INFINITE: f64 = f64::MAX;

/// `await req.json()`, uncaught: `None` is the empty 500 (V8's `SyntaxError`
/// logged, as Next logs it). The first value is the body as `JSON.parse`
/// gives it with Infinity as `null` (what `JSON.stringify` writes for it);
/// the second has each Infinity as [`INFINITE`], for the type and truthiness
/// checks.
fn read_body(route: &str, bytes: &[u8]) -> Option<(Value, Value)> {
    let text = JsonBody::text(bytes);
    let parsed = match js_string::parse(&text) {
        Ok(v) => v,
        Err(msg) => {
            threw(route, &format!("SyntaxError: {msg}"));
            return None;
        }
    };
    // Over the text `Body.json()` parses (both BOMs gone).
    let checked = JsonBody::parse_js_overflow(text.as_bytes(), &json!(INFINITE))
        .unwrap_or_else(|_| parsed.clone());
    Some((parsed, checked))
}

/// `body?.key?.trim()`: `Ok(None)` for nullish (or no object), the trimmed
/// text for a string, `Err` where `.trim` isn't a function (it throws).
pub(crate) fn trimmed<'a>(body: &'a Value, key: &str) -> Result<Option<&'a str>, ()> {
    match &body[key] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(js::trim(s))),
        _ => Err(()),
    }
}

fn key(id: String) -> JsValue {
    Some(Value::String(id))
}

/// `GET /api/schedule`.
async fn list() -> Response {
    const ROUTE: &str = "schedule";
    let sched = match boot_or_shape(ROUTE) {
        Ok(sched) => sched,
        Err(resp) => return *resp,
    };
    match sched.store().stored_jobs() {
        Ok(jobs) => json_text(StatusCode::OK, &json!({ "jobs": jobs })),
        Err(e) => failed_or_shape(ROUTE, &e),
    }
}

/// `POST /api/schedule`.
async fn create(body: Bytes) -> Response {
    const ROUTE: &str = "schedule";
    let sched = match boot_or_shape(ROUTE) {
        Ok(sched) => sched,
        Err(resp) => return *resp,
    };
    let Some((b, checked)) = read_body(ROUTE, &body) else {
        return thrown();
    };
    let name = match trimmed(&checked, "name") {
        Ok(Some(n)) if !n.is_empty() => n.to_owned(),
        Ok(_) => return error(StatusCode::BAD_REQUEST, "name required"),
        Err(()) => return threw(ROUTE, &"TypeError: body?.name?.trim is not a function"),
    };
    if !js::truthy(&checked["cron"]) {
        return error(StatusCode::BAD_REQUEST, "cron required");
    }
    match trimmed(&checked, "prompt") {
        Ok(Some(p)) if !p.is_empty() => {}
        Ok(_) => return error(StatusCode::BAD_REQUEST, "prompt required"),
        Err(()) => return threw(ROUTE, &"TypeError: body?.prompt?.trim is not a function"),
    }
    // `validateCron(input)` starts with `input.trim()`.
    let Value::String(cron_in) = &checked["cron"] else {
        return threw(ROUTE, &"TypeError: input.trim is not a function");
    };
    let cron = match cron::validate_cron(cron_in) {
        Ok(c) => c,
        Err(e) => return error(StatusCode::BAD_REQUEST, &e),
    };
    // The body is untrusted: only a known level is stored. An absent
    // `effort` reads as the explicit clear, so it is no 400.
    let effort = match checked.get("effort") {
        None => None,
        Some(v) => match parse_schedule_effort(Some(v)) {
            ScheduleEffort::Clear => None,
            ScheduleEffort::Level(level) => Some(level.to_owned()),
            ScheduleEffort::Unknown => return error(StatusCode::BAD_REQUEST, "unknown effort"),
        },
    };
    // The agent spawns here: only a registered directory.
    let Some(cwd) = trusted_cwd::trust(b["cwd"].as_str()).await else {
        return error(StatusCode::BAD_REQUEST, "unknown cwd");
    };
    let now = js_num(now_ms() as f64);
    let enabled = checked["enabled"] != Value::Bool(false);
    let mut job = Map::new();
    job.insert("id".into(), json!(uuid::Uuid::new_v4().to_string()));
    job.insert("name".into(), json!(name));
    job.insert("cron".into(), json!(cron));
    job.insert("prompt".into(), b["prompt"].clone());
    // `body.model || undefined`: any truthy value, as given.
    if js::truthy(&checked["model"]) {
        job.insert("model".into(), b["model"].clone());
    }
    if let Some(effort) = effort {
        job.insert("effort".into(), json!(effort));
    }
    job.insert("cwd".into(), json!(cwd));
    job.insert("enabled".into(), json!(enabled));
    job.insert("createdAt".into(), now.clone());
    job.insert("updatedAt".into(), now);
    let job = Value::Object(job);
    if let Err(e) = sched.store().save_job(job.clone()) {
        return failed_or_shape(ROUTE, &e);
    }
    if enabled && let Err(e) = sched.arm(&job) {
        return failed_or_shape(ROUTE, &e);
    }
    json_text(StatusCode::CREATED, &job)
}

/// `GET /api/schedule/:id`.
async fn job_get(Path(id): Path<String>) -> Response {
    const ROUTE: &str = "schedule/[id]";
    let Some(sched) = boot(ROUTE) else {
        return thrown();
    };
    match sched.store().stored_job(&key(id)) {
        Ok(Some(job)) => json_text(StatusCode::OK, &job),
        Ok(None) => not_found(),
        Err(e) => failed(ROUTE, &e),
    }
}

/// `PATCH /api/schedule/:id`.
async fn job_patch(Path(id): Path<String>, body: Bytes) -> Response {
    const ROUTE: &str = "schedule/[id]";
    let Some(sched) = boot(ROUTE) else {
        return thrown();
    };
    // Only types are read, so Infinity is its stand-in throughout.
    let Some((_, b)) = read_body(ROUTE, &body) else {
        return thrown();
    };
    // `body.cron` (no `?.`): a `null` body throws.
    if b.is_null() {
        return threw(
            ROUTE,
            &"TypeError: Cannot read properties of null (reading 'cron')",
        );
    }
    // Known fields only, merged into the job as stored at write time.
    let mut patch: JobPatch = vec![("updatedAt".into(), Some(js_num(now_ms() as f64)))];
    if let Value::String(c) = &b["cron"] {
        match cron::validate_cron(c) {
            Ok(c) => patch.push(("cron".into(), Some(json!(c)))),
            Err(e) => return error(StatusCode::BAD_REQUEST, &e),
        }
    }
    for field in ["name", "prompt"] {
        if let Value::String(s) = &b[field] {
            patch.push((field.into(), Some(json!(s))));
        }
    }
    if let Value::Bool(on) = &b["enabled"] {
        patch.push(("enabled".into(), Some(json!(on))));
    }
    // `body.model === null` (present and `null`), else a string, `""` as
    // `undefined`.
    match b.get("model") {
        Some(Value::Null) => patch.push(("model".into(), None)),
        Some(Value::String(m)) => patch.push(("model".into(), (!m.is_empty()).then(|| json!(m)))),
        _ => {}
    }
    // `body.effort !== undefined`: a level, or `null` / `""` to go back to
    // the model's default.
    if let Some(v) = b.get("effort") {
        match parse_schedule_effort(Some(v)) {
            ScheduleEffort::Unknown => return error(StatusCode::BAD_REQUEST, "unknown effort"),
            ScheduleEffort::Clear => patch.push(("effort".into(), None)),
            ScheduleEffort::Level(level) => patch.push(("effort".into(), Some(json!(level)))),
        }
    }
    if let Value::String(c) = &b["cwd"] {
        // Same rule as POST: the agent spawns here.
        let Some(cwd) = trusted_cwd::trust(Some(c)).await else {
            return error(StatusCode::BAD_REQUEST, "unknown cwd");
        };
        patch.push(("cwd".into(), Some(json!(cwd))));
    }
    // CC 2.1.302 — pointing the job at a folder, or switching it off and on,
    // changes what the next fire will do, so a past skip's reason (the
    // Schedule page's banner) no longer applies.
    if patch.iter().any(|(k, _)| k == "cwd" || k == "enabled") {
        patch.push(("lastSkipReason".into(), None));
        patch.push(("lastSkipAt".into(), None));
    }
    let id = key(id);
    let next = match sched.store().patch_job(&id, &patch) {
        Ok(Some(next)) => next,
        Ok(None) => return not_found(),
        Err(e) => return failed(ROUTE, &e),
    };
    if let Err(e) = sched.sync_timer(&id) {
        return failed(ROUTE, &e);
    }
    json_text(StatusCode::OK, &next)
}

/// `DELETE /api/schedule/:id`.
async fn job_delete(Path(id): Path<String>) -> Response {
    const ROUTE: &str = "schedule/[id]";
    let Some(sched) = boot(ROUTE) else {
        return thrown();
    };
    let id = key(id);
    sched.disarm(&id);
    match sched.store().delete_job(&id) {
        Ok(true) => json_text(StatusCode::OK, &json!({"ok": true})),
        Ok(false) => not_found(),
        Err(e) => failed(ROUTE, &e),
    }
}

/// `POST /api/schedule/:id/run-now`.
async fn run_now(Path(id): Path<String>) -> Response {
    const ROUTE: &str = "schedule/[id]/run-now";
    let Some(sched) = boot(ROUTE).cloned() else {
        return thrown();
    };
    // Its own task: a dropped request mustn't leave the job in flight.
    let run = tokio::spawn(async move { sched.run_now(&key(id)).await });
    match run.await {
        Ok(Ok(Some(run_id))) => json_text(StatusCode::ACCEPTED, &json!({ "runId": run_id })),
        Ok(Ok(None)) => not_found(),
        Ok(Err(e)) => failed(ROUTE, &e),
        Err(e) => threw(ROUTE, &e),
    }
}

/// `Number(url.searchParams.get("limit") || "50") || 50` (`""` is
/// `Number("") || 50`, the same 50).
fn run_limit(raw: Option<&str>) -> f64 {
    let n = js::to_number(raw.unwrap_or("50"));
    if n == 0.0 || n.is_nan() { 50.0 } else { n }
}

/// `r.status === "running" ? { ...r, attached: isRunAttached(r.id) } : r`
/// (`r` not `null`). A run's own `attached` keeps its place.
fn with_attached(run: Value, attached: impl Fn(&str) -> bool) -> Value {
    match run {
        Value::Object(mut r) if r.get("status").and_then(Value::as_str) == Some("running") => {
            // `liveRuns.get(r.id)`: only a string is a run's id.
            let on = r.get("id").and_then(Value::as_str).is_some_and(attached);
            r.insert("attached".into(), Value::Bool(on));
            Value::Object(r)
        }
        run => run,
    }
}

/// `GET /api/schedule/:id/runs`.
async fn runs(Path(id): Path<String>, RawQuery(query): RawQuery) -> Response {
    const ROUTE: &str = "schedule/[id]/runs";
    let Some(sched) = boot(ROUTE) else {
        return thrown();
    };
    let limit = run_limit(search_param(query.as_deref(), "limit").as_deref());
    let runs = match sched.store().list_runs(&key(id), limit) {
        Ok(r) => r,
        Err(e) => return failed(ROUTE, &e),
    };
    let mut out = Vec::with_capacity(runs.len());
    for run in runs {
        if run.is_null() {
            return threw(
                ROUTE,
                &"TypeError: Cannot read properties of null (reading 'status')",
            );
        }
        out.push(with_attached(run, |id| sched.is_run_attached(id)));
    }
    json_text(StatusCode::OK, &json!({ "runs": out }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_is_numbers_or_50() {
        for (raw, want) in [
            (None, 50.0),
            (Some(""), 50.0),
            (Some("0"), 50.0),
            (Some("-0"), 50.0),
            (Some("  "), 50.0),
            (Some("abc"), 50.0),
            (Some("2"), 2.0),
            (Some(" 2 "), 2.0),
            (Some("-3"), -3.0),
            (Some("2.5"), 2.5),
            (Some("0x10"), 16.0),
            (Some("Infinity"), f64::INFINITY),
            (Some("-Infinity"), f64::NEG_INFINITY),
        ] {
            assert_eq!(run_limit(raw), want, "{raw:?}");
        }
    }

    #[test]
    fn only_running_runs_get_attached() {
        let live = |id: &str| id == "live";
        assert_eq!(
            with_attached(json!({"id": "live", "status": "running"}), live),
            json!({"id": "live", "status": "running", "attached": true})
        );
        assert_eq!(
            js::stringify(&with_attached(
                json!({"attached": 1, "id": "x", "status": "running"}),
                live
            )),
            r#"{"attached":false,"id":"x","status":"running"}"#
        );
        assert_eq!(
            with_attached(json!({"id": 5, "status": "running"}), |_| true),
            json!({"id": 5, "status": "running", "attached": false})
        );
        for other in [
            json!({"id": "live", "status": "RUNNING"}),
            json!({"id": "live"}),
            json!(5),
            json!("running"),
            json!(["running"]),
        ] {
            assert_eq!(with_attached(other.clone(), live), other);
        }
    }

    #[test]
    fn trim_reads_like_optional_chaining() {
        let b = json!({"s": "  x\u{a0}", "n": null, "five": 5, "o": {}});
        assert_eq!(trimmed(&b, "s"), Ok(Some("x")));
        assert_eq!(trimmed(&b, "n"), Ok(None));
        assert_eq!(trimmed(&b, "missing"), Ok(None));
        assert_eq!(trimmed(&b, "five"), Err(()));
        assert_eq!(trimmed(&b, "o"), Err(()));
        for body in [json!(null), json!("str"), json!([1]), json!(7)] {
            assert_eq!(trimmed(&body, "s"), Ok(None), "{body}");
        }
    }
}
