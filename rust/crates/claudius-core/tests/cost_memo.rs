//! F05: the cost overview (`aggregateOverview`) and the Cost page
//! (`aggregate`) through the in-memory cost cache answer what the TS
//! answers after every kind of change: a transcript appended, added or
//! deleted, a replayed turn, the cache file edited (its size and mtime put
//! back) or removed, a new price table and a `modelPricing` setting. Prices
//! are applied per call, so they never go stale with the cache.
//!
//! The expected totals are worked out by hand from each turn's `costUSD`
//! (or its tokens at the table's price).
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use claudius_core::cost_aggregate::{self, Clock};
use claudius_core::litellm_pricing::PricingTable;
use claudius_core::{cost_overview, managed_settings, paths};
use jiff::tz::TimeZone;
use serde_json::{Value, json};

/// One turn on 2001-02-03, priced by its `costUSD` when given, else by
/// its 1024 input tokens.
fn turn(id: &str, model: &str, cost: Option<f64>) -> String {
    let cost = cost.map_or_else(String::new, |c| format!(r#","costUSD":{c}"#));
    format!(
        r#"{{"type":"assistant","timestamp":"2001-02-03T04:05:06Z","requestId":"r-{id}"{cost},"message":{{"id":"{id}","model":"{model}","usage":{{"input_tokens":1024}}}}}}"#
    )
}

fn write(p: &Path, lines: &[String]) {
    std::fs::write(
        p,
        lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
    )
    .unwrap();
}

fn append(p: &Path, line: &str) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
    writeln!(f, "{line}").unwrap();
}

/// A table pricing `claude-test` input at `per_token`.
fn table(per_token: f64) -> Arc<PricingTable> {
    Arc::new(PricingTable::normalize(&json!({
        "claude-test": {"input_cost_per_token": per_token, "output_cost_per_token": 0},
    })))
}

struct World {
    projects: PathBuf,
    home: PathBuf,
    clock: Clock,
}

impl World {
    fn overview(&self, table: &Arc<PricingTable>) -> Value {
        cost_overview::aggregate_overview(table.clone(), &self.clock).unwrap()
    }

    fn report(&self, table: &Arc<PricingTable>) -> Value {
        cost_aggregate::aggregate("/p", &self.clock, &mut || table.clone()).unwrap()
    }

    /// Both answers' `totalUsd`, which must agree.
    fn total(&self, table: &Arc<PricingTable>) -> f64 {
        let (o, r) = (self.overview(table), self.report(table));
        assert_eq!(o["totalUsd"], r["totalUsd"]);
        o["totalUsd"].as_f64().unwrap()
    }
}

fn mtime(p: &Path) -> SystemTime {
    std::fs::metadata(p).unwrap().modified().unwrap()
}

#[test]
fn the_overview_follows_every_change() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = root.join("home");
    assert!(paths::set_home_override(home.clone()));
    assert!(paths::set_config_dir_override(root.join("config")));
    // `aggregate("/p")` reads the same dir.
    let projects = home.join(".claude/projects/-p");
    std::fs::create_dir_all(&projects).unwrap();
    let w = World {
        projects,
        home,
        clock: Clock {
            now_ms: 981_763_200_000.0, // 2001-02-10
            tz: TimeZone::UTC,
        },
    };
    let (a, b, c, d, e) = (
        w.projects.join("a.jsonl"),
        w.projects.join("b.jsonl"),
        w.projects.join("c.jsonl"),
        w.projects.join("d.jsonl"),
        w.projects.join("e.jsonl"),
    );
    let cache = w.projects.join(cost_aggregate::CACHE_FILE);
    let t1 = table(1.0 / 1024.0);

    write(
        &a,
        &[turn("a1", "m", Some(1.0)), turn("a2", "m", Some(2.0))],
    );
    write(&b, &[turn("b1", "m", Some(4.0))]);
    assert_eq!(w.total(&t1), 7.0);
    let first = w.overview(&t1);
    assert_eq!(first["days"][0]["date"], "2001-02-03");
    assert_eq!(first["monthUsd"], 7.0);
    assert_eq!(first["projects"][0]["sessions"], 2.0);
    assert_eq!(w.total(&t1), 7.0, "unchanged");

    append(&a, &turn("a3", "m", Some(8.0)));
    assert_eq!(w.total(&t1), 15.0, "a transcript appended");
    write(&c, &[turn("c1", "m", Some(16.0))]);
    assert_eq!(w.total(&t1), 31.0, "a new transcript");
    std::fs::remove_file(&b).unwrap();
    assert_eq!(w.total(&t1), 27.0, "a transcript deleted");
    assert_eq!(w.overview(&t1)["projects"][0]["sessions"], 2.0);
    // A resumed session's replay of `a1` counts once, for the older file.
    write(&d, &[turn("a1", "m", Some(1.0))]);
    assert_eq!(w.total(&t1), 27.0, "a replayed turn");

    // The TS reads the edited cache file: `a1` now costs 9.
    let t = mtime(&cache);
    let text = std::fs::read_to_string(&cache).unwrap();
    assert_eq!(text.matches(r#""u":1,"#).count(), 2);
    std::fs::write(&cache, text.replacen(r#""u":1,"#, r#""u":9,"#, 1)).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&cache)
        .unwrap()
        .set_modified(t)
        .unwrap();
    assert_eq!(w.total(&t1), 35.0, "the cache file edited");
    std::fs::remove_file(&cache).unwrap();
    assert_eq!(w.total(&t1), 27.0, "the cache file removed");
    assert!(cache.exists());

    // Turns without a cost are priced with the call's table.
    write(&e, &[turn("e1", "claude-test", None)]);
    assert_eq!(w.total(&t1), 28.0, "priced at 1/1024 a token");
    let t2 = table(2.0 / 1024.0);
    assert_eq!(w.total(&t2), 29.0, "a new table");
    assert_eq!(w.total(&t1), 28.0, "and back");

    // A `modelPricing` multiplier (the user's setting, when no managed one
    // overrides it) applies from the next call on.
    if managed_settings::resolve_managed_model_pricing("/p").is_none() {
        let settings = w.home.join(".claude/settings.json");
        std::fs::write(&settings, r#"{"modelPricing":{"multiplier":0.5}}"#).unwrap();
        assert_eq!(w.total(&t2), 14.5, "a pricing multiplier");
        let o = w.overview(&t2);
        assert_eq!(o["pricingOverrideActive"], true);
        std::fs::remove_file(&settings).unwrap();
        assert_eq!(w.total(&t2), 29.0, "the multiplier removed");
        assert_eq!(w.overview(&t2)["pricingOverrideActive"], false);
    }
}
