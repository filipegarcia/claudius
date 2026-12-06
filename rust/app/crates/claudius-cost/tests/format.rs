//! The Cost page's formats against what the TS writes (page.tsx,
//! CostChart.tsx, ModelBreakdown.tsx, SessionCostTable.tsx,
//! LoopsBreakdown.tsx, LimitsPanel.tsx). The expected strings are what
//! node prints for the same inputs.

use chrono::{FixedOffset, Utc};
use claudius_cost::format::*;
use claudius_cost::types::{ByDay, PricingStatus};
use serde_json::json;

/// 2026-12-06T11:30:00Z.
const NOW: f64 = 1_796_556_600_000.0;

#[test]
fn to_fixed_rounds_ties_up_as_js() {
    // (1.005).toFixed(2) is "1.00" in JS: 1.005 is below the tie in binary.
    assert_eq!(to_fixed(1.005, 2), "1.00");
    assert_eq!(to_fixed(0.125, 2), "0.13");
    assert_eq!(to_fixed(2.5, 0), "3");
    assert_eq!(to_fixed(0.0005, 3), "0.001");
    assert_eq!(to_fixed(12.3456, 1), "12.3");
    assert_eq!(to_fixed(-0.0001, 2), "-0.00");
    assert_eq!(to_fixed(f64::NAN, 2), "NaN");
    assert_eq!(to_fixed(f64::INFINITY, 2), "Infinity");
    assert_eq!(to_fixed(f64::NEG_INFINITY, 2), "-Infinity");
    assert_eq!(to_fixed(1e21, 2), "1e+21");
    assert_eq!(to_fixed(0.0, 4), "0.0000");
}

#[test]
fn the_tiles_usd() {
    // page.tsx's fmtUsd.
    assert_eq!(fmt_usd_tile(0.0), "$0.00");
    assert_eq!(fmt_usd_tile(0.004_21), "$0.0042");
    assert_eq!(fmt_usd_tile(0.01), "$0.010");
    assert_eq!(fmt_usd_tile(0.5), "$0.500");
    assert_eq!(fmt_usd_tile(0.999_9), "$1.000");
    assert_eq!(fmt_usd_tile(1.0), "$1.00");
    assert_eq!(fmt_usd_tile(105.505_1), "$105.51");
    assert_eq!(fmt_usd_tile(f64::NAN), "$NaN");
}

#[test]
fn the_tables_usd() {
    // ModelBreakdown's and SessionCostTable's fmtUsd.
    assert_eq!(fmt_usd(0.0), "$0.00");
    assert_eq!(fmt_usd(0.0061), "$0.0061");
    assert_eq!(fmt_usd(0.01), "$0.010");
    assert_eq!(fmt_usd(84.412), "$84.412");
    assert_eq!(fmt_usd(1234.5), "$1234.500");
}

#[test]
fn the_charts_usd() {
    // CostChart's fmtUsdShort.
    assert_eq!(fmt_usd_short(0.0), "$0");
    assert_eq!(fmt_usd_short(0.004), "$0.004");
    assert_eq!(fmt_usd_short(0.01), "$0.01");
    assert_eq!(fmt_usd_short(0.555), "$0.56");
    assert_eq!(fmt_usd_short(1.0), "$1.0");
    assert_eq!(fmt_usd_short(12.25), "$12.3");
}

#[test]
fn tokens() {
    assert_eq!(fmt_tok(0.0), "0");
    assert_eq!(fmt_tok(999.0), "999");
    assert_eq!(fmt_tok(1000.0), "1.0K");
    assert_eq!(fmt_tok(182_000.0), "182.0K");
    assert_eq!(fmt_tok(13_000.0), "13.0K");
    assert_eq!(fmt_tok(999_999.0), "1000.0K");
    assert_eq!(fmt_tok(1_000_000.0), "1.00M");
    assert_eq!(fmt_tok(38_441_902.0), "38.44M");
    assert_eq!(fmt_tok(12.5), "12.5");
}

#[test]
fn relative_times() {
    let tz = Utc;
    assert_eq!(fmt_rel(&tz, 0.0, NOW), "\u{2014}");
    assert_eq!(fmt_rel(&tz, f64::NAN, NOW), "\u{2014}");
    assert_eq!(fmt_rel(&tz, NOW - 59_999.0, NOW), "just now");
    // A time ahead of the clock is "just now" too.
    assert_eq!(fmt_rel(&tz, NOW + 5_000.0, NOW), "just now");
    assert_eq!(fmt_rel(&tz, NOW - 60_000.0, NOW), "1m ago");
    assert_eq!(fmt_rel(&tz, NOW - 3_599_999.0, NOW), "59m ago");
    assert_eq!(fmt_rel(&tz, NOW - 3_600_000.0, NOW), "1h ago");
    assert_eq!(fmt_rel(&tz, NOW - 86_399_999.0, NOW), "23h ago");
    assert_eq!(fmt_rel(&tz, NOW - 86_400_000.0, NOW), "12/5/2026");
}

#[test]
fn locale_dates() {
    let tz = Utc;
    assert_eq!(locale_date(&tz, NOW), "12/6/2026");
    assert_eq!(locale_string(&tz, NOW), "12/6/2026, 11:30:00 AM");
    assert_eq!(
        locale_string(&tz, NOW + 2.0 * 3_600_000.0),
        "12/6/2026, 1:30:00 PM"
    );
    assert_eq!(
        locale_string(&tz, NOW - 11.5 * 3_600_000.0),
        "12/6/2026, 12:00:00 AM"
    );
    assert_eq!(locale_date(&tz, f64::NAN), "Invalid Date");
    assert_eq!(locale_string(&tz, f64::INFINITY), "Invalid Date");
    let tokyo = FixedOffset::east_opt(9 * 3600).unwrap();
    assert_eq!(locale_date(&tokyo, NOW - 12.0 * 3_600_000.0), "12/6/2026");
    assert_eq!(parse_iso("2026-12-06T11:30:00.000Z"), NOW);
    assert!(parse_iso("yesterday").is_nan());
}

#[test]
fn day_keys_are_local() {
    let tz = Utc;
    assert_eq!(day_key(&tz, NOW), "2026-12-06");
    let la = FixedOffset::west_opt(8 * 3600).unwrap();
    assert_eq!(day_key(&la, NOW - 12.0 * 3_600_000.0), "2026-12-05");
    assert_eq!(day_key(&tz, 0.0), "1970-01-01");
}

fn day(date: &str, usd: f64) -> ByDay {
    ByDay {
        date: date.into(),
        usd,
        input_tokens: 10.0,
        output_tokens: 2.0,
    }
}

#[test]
fn the_chart_window_fills_the_missing_days() {
    let data = vec![
        day("2026-12-06", 1.5),
        day("2026-12-04", 0.25),
        // Older than the window: dropped.
        day("2026-10-01", 9.0),
        // A repeated date: the later entry wins (`new Map`).
        day("2026-12-04", 0.75),
    ];
    let series = chart_series(&data, NOW, 60, &Utc);
    assert_eq!(series.len(), 60);
    assert_eq!(series[0].date, "2026-10-08");
    assert_eq!(series[59], data[0]);
    assert_eq!(series[57].usd, 0.75);
    assert_eq!(
        series[58],
        ByDay {
            date: "2026-12-05".into(),
            usd: 0.0,
            input_tokens: 0.0,
            output_tokens: 0.0,
        }
    );
    assert!(series.iter().all(|d| d.date != "2026-10-01"));
    assert_eq!(chart_series(&data, NOW, 0, &Utc), Vec::new());
}

#[test]
fn the_chart_ticks() {
    // `Math.max(0, Math.floor(len / 8) - 1)`.
    assert_eq!(chart_interval(60), 6);
    assert_eq!(chart_interval(16), 1);
    assert_eq!(chart_interval(15), 0);
    assert_eq!(chart_interval(7), 0);
    assert_eq!(chart_interval(0), 0);
    let labelled: Vec<usize> = (0..60).filter(|&i| chart_labels(i, 6)).collect();
    assert_eq!(labelled, vec![0, 7, 14, 21, 28, 35, 42, 49, 56]);
    assert!((0..5).all(|i| chart_labels(i, 0)));
    assert_eq!(chart_tick("2026-12-06"), "12-06");
    assert_eq!(chart_tick("2026"), "");
}

#[test]
fn the_limits_inputs() {
    // toInputStr.
    assert_eq!(to_input_str(None), "");
    assert_eq!(to_input_str(Some(0.0)), "");
    assert_eq!(to_input_str(Some(f64::NAN)), "");
    assert_eq!(to_input_str(Some(f64::INFINITY)), "");
    assert_eq!(to_input_str(Some(25.0)), "25");
    assert_eq!(to_input_str(Some(2.5)), "2.5");
    assert_eq!(to_input_str(Some(-1.0)), "-1");
    // parseUsd: parseFloat of the trimmed text, kept when finite and > 0.
    assert_eq!(parse_usd(" 12.50 "), 12.5);
    assert_eq!(parse_usd("3abc"), 3.0);
    assert_eq!(parse_usd(".5"), 0.5);
    assert_eq!(parse_usd("1e2"), 100.0);
    assert_eq!(parse_usd("-4"), 0.0);
    assert_eq!(parse_usd("0"), 0.0);
    assert_eq!(parse_usd(""), 0.0);
    assert_eq!(parse_usd("abc"), 0.0);
    assert_eq!(parse_usd("Infinity"), 0.0);
    // parseCount: parseInt(text, 10).
    assert_eq!(parse_count("50"), 50.0);
    assert_eq!(parse_count(" 10 "), 10.0);
    assert_eq!(parse_count("2.9"), 2.0);
    assert_eq!(parse_count("1e3"), 1.0);
    assert_eq!(parse_count("+7"), 7.0);
    assert_eq!(parse_count("-3"), 0.0);
    assert_eq!(parse_count("x1"), 0.0);
    assert_eq!(parse_count(""), 0.0);
}

#[test]
fn the_price_line() {
    let tz = Utc;
    assert_eq!(price_line(None, &tz), "Prices: LiteLLM");
    let bundle = PricingStatus {
        source: "bundle".into(),
        models: json!(84),
        fetched_at: None,
    };
    assert_eq!(
        price_line(Some(&bundle), &tz),
        "Prices: LiteLLM (bundled snapshot) \u{b7} 84 models"
    );
    let cache = PricingStatus {
        source: "cache".into(),
        models: json!(87),
        fetched_at: Some("2026-12-05T11:30:00.000Z".into()),
    };
    assert_eq!(
        price_line(Some(&cache), &tz),
        "Prices: LiteLLM (auto-updated) \u{b7} 87 models \u{b7} fetched 12/5/2026"
    );
    // An empty `fetchedAt` is falsy; a bad one is "Invalid Date".
    let empty = PricingStatus {
        fetched_at: Some(String::new()),
        ..cache.clone()
    };
    assert_eq!(
        price_line(Some(&empty), &tz),
        "Prices: LiteLLM (auto-updated) \u{b7} 87 models"
    );
    let bad = PricingStatus {
        fetched_at: Some("soon".into()),
        ..cache
    };
    assert!(price_line(Some(&bad), &tz).ends_with("fetched Invalid Date"));
    // `${models}` of a missing count.
    let none = PricingStatus {
        source: "bundle".into(),
        models: serde_json::Value::Null,
        fetched_at: None,
    };
    assert!(price_line(Some(&none), &tz).ends_with("null models"));
}

#[test]
fn the_limits_texts() {
    assert_eq!(
        cap_reached(25.4, 25.0),
        "Project daily cap reached: $25.40 of $25.00"
    );
    assert_eq!(audit_amounts(5.0412, 5.0), "$5.041 / $5.00");
    assert_eq!(
        audit_scope("session", Some("3f2a9c81-0001-4000")),
        "session \u{b7} 3f2a9c81\u{2026}"
    );
    assert_eq!(audit_scope("project", None), "project");
    assert_eq!(audit_scope("project", Some("")), "project");
    assert_eq!(first_units("abc", 8), "abc");
    // `slice` counts UTF-16 units: a cut astral character is dropped.
    assert_eq!(first_units("abcdefg\u{1F600}", 8), "abcdefg");
    assert_eq!(pager_text(1, 2, 32), "Page 2 / 2 \u{b7} 32 sessions");
}
