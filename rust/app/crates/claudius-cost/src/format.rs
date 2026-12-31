//! The Cost page's number, date and text formats, each as the TS writes it:
//! the four `fmtUsd`s (page.tsx, ModelBreakdown / SessionCostTable,
//! CostChart's `fmtUsdShort`), `fmtTok`, `fmtRel`, the chart's day window,
//! the limits inputs' `toInputStr` / `parseUsd` / `parseCount`, and the
//! footer's price line. Dates are en-US in the local zone (`toLocale…` with
//! no locale, as the desktop app runs).

use chrono::{DateTime, Datelike as _, Days, NaiveDate, TimeZone, Timelike as _};
use claudius_agent::js;

use crate::types::{ByDay, PricingStatus};

/// `—`, the page's "no value".
pub const DASH: &str = "\u{2014}";

/// `Number.prototype.toFixed(digits)`: the exact value rounded to `digits`
/// places, a tie going to the larger magnitude; `String(x)` from `1e21` up
/// and for NaN / ±Infinity.
pub fn to_fixed(x: f64, digits: u32) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    let (sign, a) = if x < 0.0 { ("-", -x) } else { ("", x + 0.0) };
    if a.is_infinite() {
        return format!("{sign}Infinity");
    }
    if a >= 1e21 {
        return format!("{sign}{}", js::number_to_string(a));
    }
    // A tie is `a = j / 2^(digits + 1)` with `j` odd: Rust's `{:.N}` rounds
    // it to even, JS up.
    let scaled = a * 2f64.powi(digits as i32 + 1);
    let body = if scaled.fract() == 0.0 && scaled % 2.0 == 1.0 {
        let n = ((scaled as u128) * 5u128.pow(digits)).div_ceil(2);
        let s = format!("{n:0>width$}", width = digits as usize + 1);
        let (int, frac) = s.split_at(s.len() - digits as usize);
        if digits == 0 {
            int.to_owned()
        } else {
            format!("{int}.{frac}")
        }
    } else {
        format!("{a:.prec$}", prec = digits as usize)
    };
    // `(-0.0001).toFixed(2)` is "-0.00", as JS writes it.
    format!("{sign}{body}")
}

/// page.tsx's `fmtUsd`: the tiles.
pub fn fmt_usd_tile(n: f64) -> String {
    if n == 0.0 {
        "$0.00".into()
    } else if n < 0.01 {
        format!("${}", to_fixed(n, 4))
    } else if n < 1.0 {
        format!("${}", to_fixed(n, 3))
    } else {
        format!("${}", to_fixed(n, 2))
    }
}

/// ModelBreakdown's and SessionCostTable's `fmtUsd`.
pub fn fmt_usd(n: f64) -> String {
    if n == 0.0 {
        "$0.00".into()
    } else if n < 0.01 {
        format!("${}", to_fixed(n, 4))
    } else {
        format!("${}", to_fixed(n, 3))
    }
}

/// CostChart's `fmtUsdShort`: the value axis and the tooltip.
pub fn fmt_usd_short(n: f64) -> String {
    if n == 0.0 {
        "$0".into()
    } else if n < 0.01 {
        format!("${}", to_fixed(n, 3))
    } else if n < 1.0 {
        format!("${}", to_fixed(n, 2))
    } else {
        format!("${}", to_fixed(n, 1))
    }
}

/// ModelBreakdown's and LoopsBreakdown's `fmtTok`: `999`, `12.3K`, `1.25M`.
pub fn fmt_tok(n: f64) -> String {
    if n < 1000.0 {
        js::number_to_string(n)
    } else if n < 1_000_000.0 {
        format!("{}K", to_fixed(n / 1000.0, 1))
    } else {
        format!("{}M", to_fixed(n / 1_000_000.0, 2))
    }
}

fn at<Tz: TimeZone>(tz: &Tz, ms: f64) -> Option<DateTime<Tz>> {
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return None;
    }
    tz.timestamp_millis_opt(ms as i64).single()
}

/// `new Date(ms).toLocaleDateString()` in en-US: `11/26/2026`.
pub fn locale_date<Tz: TimeZone>(tz: &Tz, ms: f64) -> String {
    match at(tz, ms) {
        Some(d) => format!("{}/{}/{}", d.month(), d.day(), d.year()),
        None => "Invalid Date".into(),
    }
}

/// `new Date(ms).toLocaleString()` in en-US: `11/26/2026, 8:00:00 PM`.
pub fn locale_string<Tz: TimeZone>(tz: &Tz, ms: f64) -> String {
    let Some(d) = at(tz, ms) else {
        return "Invalid Date".into();
    };
    let (pm, h) = d.hour12();
    format!(
        "{}/{}/{}, {h}:{:02}:{:02} {}",
        d.month(),
        d.day(),
        d.year(),
        d.minute(),
        d.second(),
        if pm { "PM" } else { "AM" }
    )
}

/// `new Date(iso)`'s time value for the ISO strings the server writes
/// (`toISOString()`, RFC 3339); NaN for anything else.
pub fn parse_iso(s: &str) -> f64 {
    DateTime::parse_from_rfc3339(s).map_or(f64::NAN, |d| d.timestamp_millis() as f64)
}

/// SessionCostTable's and LoopsBreakdown's `fmtRel` against `now_ms`:
/// `—` for none (0 or NaN), `just now`, `5m ago`, `3h ago`, then the date.
pub fn fmt_rel<Tz: TimeZone>(tz: &Tz, ms: f64, now_ms: f64) -> String {
    if ms == 0.0 || ms.is_nan() {
        return DASH.into();
    }
    let diff = now_ms - ms;
    if diff < 60_000.0 {
        "just now".into()
    } else if diff < 3_600_000.0 {
        format!("{}m ago", js::number_to_string((diff / 60_000.0).floor()))
    } else if diff < 86_400_000.0 {
        format!(
            "{}h ago",
            js::number_to_string((diff / 3_600_000.0).floor())
        )
    } else {
        locale_date(tz, ms)
    }
}

/// CostChart's `dayKey(ms)`: the local `YYYY-MM-DD`.
pub fn day_key<Tz: TimeZone>(tz: &Tz, ms: f64) -> String {
    match at(tz, ms) {
        Some(d) => date_key(d.date_naive()),
        None => "NaN-NaN-NaN".into(),
    }
}

fn date_key(d: NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

/// CostChart's series: the trailing `days` calendar days up to `today_ms`'s
/// (`trailingDays`: dates, not 24-hour steps, which skip or repeat a day
/// where the clocks change), oldest first, each the report's day or a zero
/// bar.
pub fn chart_series<Tz: TimeZone>(data: &[ByDay], today_ms: f64, days: u32, tz: &Tz) -> Vec<ByDay> {
    let today = at(tz, today_ms).map(|d| d.date_naive());
    (0..days)
        .rev()
        .map(|i| {
            let date = today
                .and_then(|d| d.checked_sub_days(Days::new(u64::from(i))))
                .map_or_else(|| "NaN-NaN-NaN".into(), date_key);
            // `new Map(data.map(...))`: the last entry for a date wins.
            data.iter()
                .rev()
                .find(|d| d.date == date)
                .cloned()
                .unwrap_or(ByDay {
                    date,
                    usd: 0.0,
                    input_tokens: 0.0,
                    output_tokens: 0.0,
                })
        })
        .collect()
}

/// The XAxis's `interval`: `Math.max(0, Math.floor(len / 8) - 1)`.
pub fn chart_interval(len: usize) -> usize {
    (len / 8).saturating_sub(1)
}

/// Whether recharts labels the `i`th band with `interval`: every
/// `interval + 1`th tick from the first.
pub fn chart_labels(i: usize, interval: usize) -> bool {
    i.is_multiple_of(interval + 1)
}

/// The XAxis's `tickFormatter`: `v.slice(5)`, the `MM-DD`.
pub fn chart_tick(date: &str) -> String {
    date.chars().skip(5).collect()
}

/// LimitsPanel's `toInputStr`: `""` for none, 0, NaN or ±Infinity, else
/// `String(n)`.
pub fn to_input_str(n: Option<f64>) -> String {
    match n {
        Some(n) if n != 0.0 && n.is_finite() => js::number_to_string(n),
        _ => String::new(),
    }
}

/// LimitsPanel's `parseUsd`: `parseFloat(s.trim())` when finite and above
/// 0, else 0.
pub fn parse_usd(s: &str) -> f64 {
    let v = claudius_theme::js::parse_float(js::trim(s));
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

/// LimitsPanel's `parseCount`: `parseInt(s.trim(), 10)` when finite and
/// above 0, else 0.
pub fn parse_count(s: &str) -> f64 {
    let v = js::parse_int(js::trim(s));
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

/// The footer's `Prices: …` line (page.tsx:233–240).
pub fn price_line<Tz: TimeZone>(status: Option<&PricingStatus>, tz: &Tz) -> String {
    let mut s = String::from("Prices: ");
    match status {
        None => s.push_str("LiteLLM"),
        Some(p) => {
            s.push_str(if p.source == "cache" {
                "LiteLLM (auto-updated)"
            } else {
                "LiteLLM (bundled snapshot)"
            });
            s.push_str(&format!(" \u{b7} {} models", p.models_text()));
            if let Some(at) = p.fetched_at.as_deref().filter(|a| !a.is_empty()) {
                s.push_str(&format!(
                    " \u{b7} fetched {}",
                    locale_date(tz, parse_iso(at))
                ));
            }
        }
    }
    s
}

/// The breach banner (LimitsPanel.tsx:84).
pub fn cap_reached(today_usd: f64, cap_usd: f64) -> String {
    format!(
        "Project daily cap reached: ${} of ${}",
        to_fixed(today_usd, 2),
        to_fixed(cap_usd, 2)
    )
}

/// An audit row's amounts (LimitsPanel.tsx:196).
pub fn audit_amounts(spent_usd: f64, cap_usd: f64) -> String {
    format!("${} / ${}", to_fixed(spent_usd, 3), to_fixed(cap_usd, 2))
}

/// An audit row's scope and target: `session · 3f2a9c81…`.
pub fn audit_scope(scope: &str, target: Option<&str>) -> String {
    match target.filter(|t| !t.is_empty()) {
        Some(t) => format!("{scope} \u{b7} {}\u{2026}", first_units(t, 8)),
        None => scope.to_owned(),
    }
}

/// `s.slice(0, n)` (UTF-16 units; an astral character cut in half is
/// dropped).
pub fn first_units(s: &str, n: usize) -> String {
    let mut used = 0;
    let mut out = String::new();
    for c in s.chars() {
        used += c.len_utf16();
        if used > n {
            break;
        }
        out.push(c);
    }
    out
}

/// The sessions table's pager: `Page 2 / 3 · 61 sessions`.
pub fn pager_text(page: usize, total_pages: usize, sessions: usize) -> String {
    format!(
        "Page {} / {total_pages} \u{b7} {sessions} sessions",
        page + 1
    )
}
