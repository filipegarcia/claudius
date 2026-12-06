//! [`FixtureCostData`]: the Cost page's requests answered from memory, for
//! the app over its fixture, the tests and the screenshots. Each answer is
//! settable (a value, an error, or never answering, for the loading
//! states), and every call is logged.

use std::sync::{Arc, Mutex};

use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Value, json};

use crate::data::{CostData, CostFuture, Saved};
use crate::format::day_key;
use crate::types::{
    AuditEvent, ByDay, ByModel, BySession, CostReport, Limits, LimitsInput, LimitsState, LoopRow,
    PricingStatus,
};

/// A request the page made.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Cost(String),
    Loops(String),
    PriceStatus,
    RefreshPrices,
    Limits(String),
    SaveLimits(String, LimitsInput),
}

/// How an answer comes back.
#[derive(Clone, Debug)]
pub enum Answer<T> {
    Ready(T),
    /// Never: the request stays in flight.
    Pending,
}

impl<T: Clone + Send + 'static> Answer<T> {
    fn future(&self) -> BoxFuture<'static, T> {
        match self {
            Answer::Ready(v) => futures::future::ready(v.clone()).boxed(),
            Answer::Pending => futures::future::pending().boxed(),
        }
    }
}

struct Inner {
    cost: Answer<Result<CostReport, String>>,
    loops: Answer<Result<Option<Vec<LoopRow>>, String>>,
    price_status: Answer<Option<PricingStatus>>,
    refresh: Answer<Result<Value, String>>,
    /// What a refresh that worked moves the status to.
    refreshed_status: Option<PricingStatus>,
    limits: Answer<Result<Option<LimitsState>, String>>,
    /// `None`: a save answers ok with the state, the caps replaced.
    save: Option<Answer<Result<Saved, String>>>,
    calls: Vec<Call>,
}

/// The page's data from memory (cheap to clone: the clones share it).
#[derive(Clone)]
pub struct FixtureCostData {
    inner: Arc<Mutex<Inner>>,
}

const DAY: f64 = 86_400_000.0;

/// The demo's project root.
pub const DEMO_CWD: &str = "/Users/demo/src/claudius";

/// A day's spend in the demo: a working-week shape with a few spikes.
fn demo_usd(i: u32) -> f64 {
    let weekday = i % 7;
    let base = match weekday {
        5 | 6 => 0.35,
        _ => 2.4 + f64::from((i * 37) % 11) * 0.31,
    };
    let spike = if i % 13 == 4 { 6.8 } else { 0.0 };
    ((base + spike) * 1000.0).round() / 1000.0
}

/// The demo report at `now_ms` (its days end today, in the local zone).
pub fn demo_report(now_ms: f64) -> CostReport {
    let tz = chrono::Local;
    let mut by_day = Vec::new();
    // 41 days of history with three idle days, oldest first.
    for back in (0..41u32).rev() {
        if back == 9 || back == 10 || back == 23 {
            continue;
        }
        let usd = demo_usd(back);
        by_day.push(ByDay {
            date: day_key(&tz, now_ms - f64::from(back) * DAY),
            usd,
            input_tokens: (usd * 41_000.0).round(),
            output_tokens: (usd * 9_500.0).round(),
        });
    }
    let titles = [
        Some("Port the Cost page to GPUI"),
        Some("Fix the flaky sessions search test"),
        None,
        Some("Refactor the limits store"),
        Some("Add the loops breakdown"),
        Some("Investigate the slow cold start on the packaged build"),
        None,
        Some("Wire the price refresh"),
    ];
    let models = ["claude-opus-4-5", "claude-sonnet-4-5", "claude-haiku-4-5"];
    let mut by_session = Vec::new();
    for i in 0..32u32 {
        let id = format!(
            "{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
            0x3f2a_9c81u32.wrapping_mul(i + 1),
            (i * 2_731) % 0xffff,
            (i * 97) % 0xfff,
            (i * 41) % 0xfff,
            u64::from(i) * 0x9e37_79b9
        );
        let last = now_ms - f64::from(i * i) * 1_800_000.0 - f64::from(i) * 47_000.0 - 20_000.0;
        let first = last - f64::from(1 + i % 5) * 3_600_000.0;
        let total = ((f64::from((i * 53) % 97) * 0.173 + 0.004 * f64::from(i % 3)) * 1000.0)
            .round()
            / 1000.0;
        by_session.push(BySession {
            session_id: id,
            first_seen_ms: first,
            last_seen_ms: last,
            num_turns: f64::from(3 + (i * 7) % 61),
            total_usd: if i == 7 { 0.0042 } else { total },
            model: (i != 5).then(|| models[(i % 3) as usize].to_owned()),
            title: titles[(i % 8) as usize].map(str::to_owned),
            account_id: None,
            account_label: None,
        });
    }
    let by_model = vec![
        ByModel {
            model: "claude-opus-4-5".into(),
            usd: 84.412,
            input_tokens: 1_204_331.0,
            output_tokens: 402_118.0,
            cache_read_tokens: 38_441_902.0,
            cache_write_tokens: 2_311_870.0,
        },
        ByModel {
            model: "claude-sonnet-4-5".into(),
            usd: 21.087,
            input_tokens: 690_004.0,
            output_tokens: 188_512.0,
            cache_read_tokens: 11_872_300.0,
            cache_write_tokens: 940_112.0,
        },
        ByModel {
            model: "claude-haiku-4-5".into(),
            usd: 0.0061,
            input_tokens: 4_211.0,
            output_tokens: 812.0,
            cache_read_tokens: 0.0,
            cache_write_tokens: 0.0,
        },
    ];
    let today = by_day.last().map_or(0.0, |d| d.usd);
    let sum = |n: u32| -> f64 {
        let from = day_key(&tz, now_ms - f64::from(n - 1) * DAY);
        by_day
            .iter()
            .filter(|d| d.date >= from)
            .map(|d| d.usd)
            .sum()
    };
    CostReport {
        total_usd: 105.5051,
        today_usd: today,
        week_usd: sum(7),
        month_usd: sum(30),
        by_day,
        by_session,
        by_model,
        pricing_override_active: false,
        accounts_configured: 1.0,
        note: Some(
            "Computed from ~/.claude/projects JSONL, priced with LiteLLM list prices.".into(),
        ),
    }
}

/// The demo's Loops rows.
pub fn demo_loops(now_ms: f64) -> Vec<LoopRow> {
    vec![
        LoopRow {
            session_id: "8c1e5f02-77aa-4c19-9d0e-2b6f1a3c4d5e".into(),
            session_title: Some("Babysit the release PRs".into()),
            run_count: 46.0,
            total_tokens: 1_873_220.0,
            tokens_per_run: 40_722.0,
            last_run: now_ms - 240_000.0,
            last_prompt: "/loop 10m check the release PRs".into(),
        },
        LoopRow {
            session_id: "1d9b0a77-3e21-4f88-b2c4-90aa11ee2233".into(),
            session_title: None,
            run_count: 12.0,
            total_tokens: 98_400.0,
            tokens_per_run: 8_200.0,
            last_run: now_ms - 5.5 * 3_600_000.0,
            last_prompt: "/loop watch the CI run".into(),
        },
        LoopRow {
            session_id: "f4a0c3b9-5d6e-4a7b-8c9d-0e1f2a3b4c5d".into(),
            session_title: Some("Nightly dependency audit".into()),
            run_count: 3.0,
            total_tokens: 912.0,
            tokens_per_run: 304.0,
            last_run: now_ms - 3.2 * DAY,
            last_prompt: "/loop audit the lockfile".into(),
        },
    ]
}

/// The demo's limits: two caps set, a breach and an override logged.
pub fn demo_limits(now_ms: f64) -> LimitsState {
    let iso = |ms: f64| {
        chrono::DateTime::from_timestamp_millis(ms as i64)
            .map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
            .unwrap_or_default()
    };
    LimitsState {
        limits: Limits {
            project_daily_usd: Some(25.0),
            session_usd: Some(5.0),
            max_web_searches: Some(0.0),
            max_subagents: Some(40.0),
        },
        overrides: serde_json::Map::new(),
        audit: vec![
            AuditEvent {
                ts: iso(now_ms - 2.0 * DAY),
                kind: "breach".into(),
                scope: "session".into(),
                target: Some("3f2a9c81-0001-4000-a000-000000000000".into()),
                cap_usd: 5.0,
                spent_usd: 5.0412,
            },
            AuditEvent {
                ts: iso(now_ms - 2.0 * DAY + 90_000.0),
                kind: "override".into(),
                scope: "session".into(),
                target: Some("3f2a9c81-0001-4000-a000-000000000000".into()),
                cap_usd: 5.0,
                spent_usd: 5.0412,
            },
        ],
    }
}

/// The demo's price status: refreshed from LiteLLM a day ago.
pub fn demo_price_status(now_ms: f64) -> PricingStatus {
    PricingStatus {
        source: "cache".into(),
        models: json!(87),
        fetched_at: chrono::DateTime::from_timestamp_millis((now_ms - DAY) as i64)
            .map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()),
    }
}

impl FixtureCostData {
    /// Answers for an empty project: no spend, no loops, no limits.
    pub fn empty() -> Self {
        FixtureCostData {
            inner: Arc::new(Mutex::new(Inner {
                cost: Answer::Ready(Ok(CostReport {
                    note: Some(
                        "Computed from ~/.claude/projects JSONL, priced with LiteLLM list prices."
                            .into(),
                    ),
                    ..CostReport::default()
                })),
                loops: Answer::Ready(Ok(Some(Vec::new()))),
                price_status: Answer::Ready(Some(PricingStatus {
                    source: "bundle".into(),
                    models: json!(84),
                    fetched_at: None,
                })),
                refresh: Answer::Ready(Ok(json!({
                    "ok": true, "models": 87, "source": "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json"
                }))),
                refreshed_status: None,
                limits: Answer::Ready(Ok(Some(LimitsState::default()))),
                save: None,
                calls: Vec::new(),
            })),
        }
    }

    /// The demo project at `now_ms`.
    pub fn demo_at(now_ms: f64) -> Self {
        let f = FixtureCostData::empty();
        {
            let mut i = f.lock();
            i.cost = Answer::Ready(Ok(demo_report(now_ms)));
            i.loops = Answer::Ready(Ok(Some(demo_loops(now_ms))));
            i.price_status = Answer::Ready(Some(demo_price_status(now_ms)));
            i.refreshed_status = Some(demo_price_status(now_ms + 86_400_000.0));
            i.limits = Answer::Ready(Ok(Some(demo_limits(now_ms))));
        }
        f
    }

    /// The demo project now.
    pub fn demo() -> Self {
        FixtureCostData::demo_at(now_ms())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_cost(&self, a: Answer<Result<CostReport, String>>) {
        self.lock().cost = a;
    }
    pub fn set_loops(&self, a: Answer<Result<Option<Vec<LoopRow>>, String>>) {
        self.lock().loops = a;
    }
    pub fn set_price_status(&self, a: Answer<Option<PricingStatus>>) {
        self.lock().price_status = a;
    }
    pub fn set_refresh(&self, a: Answer<Result<Value, String>>) {
        self.lock().refresh = a;
    }
    pub fn set_limits(&self, a: Answer<Result<Option<LimitsState>, String>>) {
        self.lock().limits = a;
    }
    pub fn set_save(&self, a: Option<Answer<Result<Saved, String>>>) {
        self.lock().save = a;
    }

    /// The requests so far, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.lock().calls.clone()
    }

    /// How many requests matched `f`.
    pub fn count(&self, f: impl Fn(&Call) -> bool) -> usize {
        self.lock().calls.iter().filter(|c| f(c)).count()
    }
}

/// `Date.now()`.
pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

impl CostData for FixtureCostData {
    fn cost(&self, cwd: &str) -> CostFuture<CostReport> {
        let mut i = self.lock();
        i.calls.push(Call::Cost(cwd.to_owned()));
        i.cost.future()
    }

    fn loops(&self, cwd: &str) -> CostFuture<Option<Vec<LoopRow>>> {
        let mut i = self.lock();
        i.calls.push(Call::Loops(cwd.to_owned()));
        i.loops.future()
    }

    fn price_status(&self) -> BoxFuture<'static, Option<PricingStatus>> {
        let mut i = self.lock();
        i.calls.push(Call::PriceStatus);
        i.price_status.future()
    }

    fn refresh_prices(&self) -> CostFuture<Value> {
        let mut i = self.lock();
        i.calls.push(Call::RefreshPrices);
        let worked =
            matches!(&i.refresh, Answer::Ready(Ok(v)) if v.get("ok") == Some(&json!(true)));
        if worked && let Some(s) = i.refreshed_status.clone() {
            i.price_status = Answer::Ready(Some(s));
        }
        i.refresh.future()
    }

    fn limits(&self, cwd: &str) -> CostFuture<Option<LimitsState>> {
        let mut i = self.lock();
        i.calls.push(Call::Limits(cwd.to_owned()));
        i.limits.future()
    }

    fn save_limits(&self, cwd: &str, limits: LimitsInput) -> CostFuture<Saved> {
        let mut i = self.lock();
        i.calls.push(Call::SaveLimits(cwd.to_owned(), limits));
        if let Some(a) = &i.save {
            return a.future();
        }
        // The route keeps each number `>= 0` (limits-store.ts `setLimits`).
        let mut state = match &i.limits {
            Answer::Ready(Ok(Some(s))) => s.clone(),
            _ => LimitsState::default(),
        };
        state.limits = Limits {
            project_daily_usd: Some(limits.project_daily_usd),
            session_usd: Some(limits.session_usd),
            max_web_searches: Some(limits.max_web_searches),
            max_subagents: Some(limits.max_subagents),
        };
        i.limits = Answer::Ready(Ok(Some(state.clone())));
        futures::future::ready(Ok(Saved::Ok(Some(state)))).boxed()
    }
}
