//! The wire shapes the Cost page reads: `CostReport` (`GET /api/cost`,
//! `lib/server/cost-aggregate.ts`), `LoopBreakdownRow` (`GET
//! /api/cost/loops`, `loop-ticks-db.ts`), `PricingStatus` (`GET
//! /api/cost/refresh-prices`, `litellm-pricing.ts`) and `LimitsState` (`GET
//! /api/limits`, `limits-store.ts`). Every field defaults, as the TS reads a
//! missing one as `undefined` and draws on.

use claudius_agent::js;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// A JSON number, or 0 for anything else (`null`, a missing key).
fn num<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(Value::deserialize(d)?.as_f64().unwrap_or(0.0))
}

/// A JSON number, or none for anything else.
fn opt_num<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(Value::deserialize(d)?.as_f64())
}

/// A JSON string, or none for anything else.
fn opt_str<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => Some(s),
        _ => None,
    })
}

/// `!!v`.
fn truthy<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(js::truthy(&Value::deserialize(d)?))
}

/// A JSON string, `String(v)` of any other value but `null`.
fn str_of<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => String::new(),
        v => js::to_string(Some(&v)),
    })
}

/// `ByDay`: one day of the chart.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ByDay {
    #[serde(deserialize_with = "str_of")]
    pub date: String,
    #[serde(deserialize_with = "num")]
    pub usd: f64,
    #[serde(deserialize_with = "num")]
    pub input_tokens: f64,
    #[serde(deserialize_with = "num")]
    pub output_tokens: f64,
}

/// `BySession`: one row of the sessions table.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BySession {
    #[serde(deserialize_with = "str_of")]
    pub session_id: String,
    #[serde(deserialize_with = "num")]
    pub first_seen_ms: f64,
    #[serde(deserialize_with = "num")]
    pub last_seen_ms: f64,
    #[serde(deserialize_with = "num")]
    pub num_turns: f64,
    #[serde(deserialize_with = "num")]
    pub total_usd: f64,
    #[serde(deserialize_with = "opt_str", skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(deserialize_with = "opt_str", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(deserialize_with = "opt_str", skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(deserialize_with = "opt_str", skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
}

/// `ByModel`: one card of the model breakdown.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ByModel {
    #[serde(deserialize_with = "str_of")]
    pub model: String,
    #[serde(deserialize_with = "num")]
    pub usd: f64,
    #[serde(deserialize_with = "num")]
    pub input_tokens: f64,
    #[serde(deserialize_with = "num")]
    pub output_tokens: f64,
    #[serde(deserialize_with = "num")]
    pub cache_read_tokens: f64,
    #[serde(deserialize_with = "num")]
    pub cache_write_tokens: f64,
}

/// `CostReport`, the answer of `GET /api/cost`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CostReport {
    #[serde(deserialize_with = "num")]
    pub total_usd: f64,
    #[serde(deserialize_with = "num")]
    pub today_usd: f64,
    #[serde(deserialize_with = "num")]
    pub week_usd: f64,
    #[serde(deserialize_with = "num")]
    pub month_usd: f64,
    pub by_day: Vec<ByDay>,
    pub by_session: Vec<BySession>,
    pub by_model: Vec<ByModel>,
    #[serde(deserialize_with = "truthy")]
    pub pricing_override_active: bool,
    #[serde(deserialize_with = "num")]
    pub accounts_configured: f64,
    #[serde(deserialize_with = "opt_str", skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `LoopBreakdownRow`: one row of the Loops table.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LoopRow {
    #[serde(deserialize_with = "str_of")]
    pub session_id: String,
    #[serde(deserialize_with = "opt_str")]
    pub session_title: Option<String>,
    #[serde(deserialize_with = "num")]
    pub run_count: f64,
    #[serde(deserialize_with = "num")]
    pub total_tokens: f64,
    #[serde(deserialize_with = "num")]
    pub tokens_per_run: f64,
    #[serde(deserialize_with = "num")]
    pub last_run: f64,
    #[serde(deserialize_with = "str_of")]
    pub last_prompt: String,
}

/// `PricingStatus`, the answer of `GET /api/cost/refresh-prices`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PricingStatus {
    #[serde(deserialize_with = "str_of")]
    pub source: String,
    pub models: Value,
    #[serde(deserialize_with = "opt_str", skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
}

impl PricingStatus {
    /// `${priceStatus.models}`.
    pub fn models_text(&self) -> String {
        js::to_string(Some(&self.models))
    }
}

/// `Limits`: the caps, each 0 or missing when off.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Limits {
    #[serde(deserialize_with = "opt_num", skip_serializing_if = "Option::is_none")]
    pub project_daily_usd: Option<f64>,
    #[serde(deserialize_with = "opt_num", skip_serializing_if = "Option::is_none")]
    pub session_usd: Option<f64>,
    #[serde(deserialize_with = "opt_num", skip_serializing_if = "Option::is_none")]
    pub max_web_searches: Option<f64>,
    #[serde(deserialize_with = "opt_num", skip_serializing_if = "Option::is_none")]
    pub max_subagents: Option<f64>,
}

/// `LimitsAuditEvent`: one row of the audit log.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AuditEvent {
    #[serde(deserialize_with = "str_of")]
    pub ts: String,
    #[serde(deserialize_with = "str_of")]
    pub kind: String,
    #[serde(deserialize_with = "str_of")]
    pub scope: String,
    #[serde(deserialize_with = "opt_str", skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(deserialize_with = "num")]
    pub cap_usd: f64,
    #[serde(deserialize_with = "num")]
    pub spent_usd: f64,
}

/// `LimitsState`, the answer of `/api/limits`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct LimitsState {
    pub limits: Limits,
    pub overrides: Map<String, Value>,
    pub audit: Vec<AuditEvent>,
}

/// The body of `PUT /api/limits`: the four parsed inputs, in the order
/// LimitsPanel's `onSave` writes them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LimitsInput {
    pub project_daily_usd: f64,
    pub session_usd: f64,
    pub max_web_searches: f64,
    pub max_subagents: f64,
    /// The four as the form got them: a cap left as it was keeps its stored
    /// value (GF220).
    pub base: Option<[f64; 4]>,
}

impl LimitsInput {
    /// `JSON.stringify({projectDailyUsd, sessionUsd, maxWebSearches,
    /// maxSubagents})`, then `base`.
    pub fn to_json(&self) -> String {
        let caps = |v: [f64; 4]| {
            let [day, session, searches, agents] = v.map(js::number_to_string);
            format!(
                "\"projectDailyUsd\":{day},\"sessionUsd\":{session},\"maxWebSearches\":{searches},\"maxSubagents\":{agents}"
            )
        };
        let own = caps([
            self.project_daily_usd,
            self.session_usd,
            self.max_web_searches,
            self.max_subagents,
        ]);
        match self.base {
            Some(base) => format!("{{{own},\"base\":{{{}}}}}", caps(base)),
            None => format!("{{{own}}}"),
        }
    }
}
