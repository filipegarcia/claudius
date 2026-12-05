//! The Cost page's read routes (D18b): `GET /api/cost`
//! (`app/api/cost/route.ts`), `GET /api/cost/loops`
//! (`app/api/cost/loops/route.ts`) and `GET /api/cost/overview`
//! (`app/api/cost/overview/route.ts`), over [`claudius_core::cost_aggregate`],
//! [`claudius_core::cost_overview`] and
//! [`claudius_core::loop_ticks_db::list_loop_breakdown_js`].
//!
//! - `cost` and `cost/loops` resolve `?cwd=` to a trusted cwd first (400
//!   `unknown cwd`); the report or `{loops}` is a 200, and anything the
//!   module throws a 500 `{error: err.message}`.
//! - `cost/overview` takes no input. Concurrent requests share one run
//!   (`getCostOverview`'s in-flight promise), which is forgotten once it
//!   settles; a throw is a 500 `{error}`.
//!
//! Turns are priced with the process's LiteLLM table
//! ([`crate::cost_prices::pricing`]), so a `cost/refresh-prices` POST shows
//! up here at once. The day keys use the process's zone (`TZ` first).

use std::future::Future;
use std::sync::Mutex;

use axum::Router;
use axum::extract::{RawQuery, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use claudius_core::cost_aggregate::{self, Clock};
use claudius_core::{cost_overview, js_string, loop_ticks_db, trusted_cwd};
use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use serde_json::{Value, json};

use crate::AppState;
use crate::body::thrown;
use crate::cost_prices::pricing;
use crate::session_transcript::search_param;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/cost", get(get_cost))
        .route("/api/cost/loops", get(get_loops))
        .route("/api/cost/overview", get(get_overview))
}

fn json_text(status: StatusCode, text: String) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], text).into_response()
}

/// `NextResponse.json(v)` / `NextResponse.json({error}, {status: 500})`.
fn answer(r: Result<Value, String>) -> Response {
    match r {
        Ok(v) => json_text(StatusCode::OK, js_string::stringify(&v)),
        Err(e) => json_text(
            StatusCode::INTERNAL_SERVER_ERROR,
            js_string::stringify(&json!({ "error": e })),
        ),
    }
}

fn unknown_cwd() -> Response {
    json_text(
        StatusCode::BAD_REQUEST,
        json!({"error": "unknown cwd"}).to_string(),
    )
}

/// `resolveTrustedCwd(url.searchParams.get("cwd"))`.
fn trusted(q: Option<&str>) -> Option<String> {
    trusted_cwd::resolve_trusted_cwd(search_param(q, "cwd").as_deref())
}

async fn blocking(f: impl FnOnce() -> Response + Send + 'static) -> Response {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| thrown())
}

/// `GET /api/cost`.
async fn get_cost(State(app): State<AppState>, RawQuery(query): RawQuery) -> Response {
    let prices = pricing(&app);
    let rt = tokio::runtime::Handle::current();
    blocking(move || {
        let Some(cwd) = trusted(query.as_deref()) else {
            return unknown_cwd();
        };
        let mut table = || rt.block_on(prices.get_pricing_table());
        answer(cost_aggregate::aggregate(
            &cwd,
            &Clock::system(),
            &mut table,
        ))
    })
    .await
}

/// `GET /api/cost/loops`.
async fn get_loops(RawQuery(query): RawQuery) -> Response {
    blocking(move || {
        let Some(cwd) = trusted(query.as_deref()) else {
            return unknown_cwd();
        };
        answer(loop_ticks_db::list_loop_breakdown_js(&cwd).map(|loops| json!({ "loops": loops })))
    })
    .await
}

/// A computation shared by every caller that arrives while it runs:
/// `inflight ??= run().finally(() => { inflight = null; })`.
struct Inflight<T: 'static> {
    slot: Mutex<Option<Shared<BoxFuture<'static, T>>>>,
}

/// Forgets its [`Inflight`]'s computation when dropped.
struct Settled<T: 'static>(&'static Inflight<T>);

impl<T> Drop for Settled<T> {
    fn drop(&mut self) {
        *self.0.slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl<T: Clone + Send + Sync + 'static> Inflight<T> {
    const fn new() -> Inflight<T> {
        Inflight {
            slot: Mutex::new(None),
        }
    }

    /// The computation in flight, else `start()`'s, spawned. It is
    /// forgotten as it settles (before any caller sees its answer), a
    /// panic included, which answers `failed()`.
    fn join<F>(
        &'static self,
        start: impl FnOnce() -> F,
        failed: fn() -> T,
    ) -> Shared<BoxFuture<'static, T>>
    where
        F: Future<Output = T> + Send + 'static,
    {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(f) = slot.as_ref() {
            return f.clone();
        }
        let run = start();
        // The slot stays locked until it holds the run, so a run that
        // settles at once still forgets itself after.
        let task = tokio::spawn(async move {
            let _settled = Settled(self);
            run.await
        });
        let shared = async move { task.await.unwrap_or_else(|_| failed()) }
            .boxed()
            .shared();
        *slot = Some(shared.clone());
        shared
    }
}

/// `inflight`: the overview being computed.
static INFLIGHT: Inflight<Result<Value, String>> = Inflight::new();

fn overview_failed() -> Result<Value, String> {
    Err("the cost overview task failed".into())
}

/// `getCostOverview()`.
fn cost_overview_run(app: &AppState) -> Shared<BoxFuture<'static, Result<Value, String>>> {
    INFLIGHT.join(
        || {
            let prices = pricing(app);
            async move {
                let table = prices.get_pricing_table().await;
                tokio::task::spawn_blocking(move || {
                    cost_overview::aggregate_overview(table, &Clock::system())
                })
                .await
                .unwrap_or_else(|_| overview_failed())
            }
        },
        overview_failed,
    )
}

/// `GET /api/cost/overview`.
async fn get_overview(State(app): State<AppState>) -> Response {
    answer(cost_overview_run(&app).await)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A run that counts itself, then waits for `gate`.
    fn gated(
        runs: &Arc<AtomicU32>,
        gate: tokio::sync::oneshot::Receiver<()>,
    ) -> impl FnOnce() -> BoxFuture<'static, u32> {
        let runs = runs.clone();
        move || {
            async move {
                let n = runs.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = gate.await;
                n
            }
            .boxed()
        }
    }

    /// `getCostOverview()`'s join: callers that arrive while a run is in
    /// flight share it, and one that arrives after it settled starts the
    /// next.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_callers_share_one_run() {
        static JOIN: Inflight<u32> = Inflight::new();
        let runs = Arc::new(AtomicU32::new(0));
        let (open, gate) = tokio::sync::oneshot::channel();
        let first = JOIN.join(gated(&runs, gate), || 0);
        // A later caller's own run would count itself and finish at once.
        let mut callers = vec![tokio::spawn(first.clone())];
        for _ in 0..7 {
            let (_, gate) = tokio::sync::oneshot::channel::<()>();
            callers.push(tokio::spawn(JOIN.join(gated(&runs, gate), || 0)));
        }
        open.send(()).unwrap();
        for c in callers {
            assert_eq!(c.await.unwrap(), 1);
        }
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // Settled, so forgotten: the next caller runs again.
        let (open, gate) = tokio::sync::oneshot::channel();
        let next = JOIN.join(gated(&runs, gate), || 0);
        open.send(()).unwrap();
        assert_eq!(next.await, 2);
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    /// A run that panics answers `failed()` to everyone waiting on it, and
    /// is forgotten too.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_panicking_run_fails_and_is_forgotten() {
        static JOIN: Inflight<u32> = Inflight::new();
        let (open, gate) = tokio::sync::oneshot::channel::<()>();
        let run = move || {
            async move {
                let _ = gate.await;
                panic!("the run failed");
            }
            .boxed()
        };
        let a = JOIN.join(run, || 7);
        let b = JOIN.join(|| async { 1 }.boxed(), || 8);
        open.send(()).unwrap();
        assert_eq!((a.await, b.await), (7, 7));
        assert_eq!(JOIN.join(|| async { 3 }.boxed(), || 9).await, 3);
    }
}
