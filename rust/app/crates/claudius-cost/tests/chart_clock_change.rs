//! GF107: the daily chart where the clocks change. Alone in its binary: it
//! sets the process's `TZ`.

use chrono::Local;
use claudius_cost::format::{chart_series, day_key};

#[test]
fn the_chart_has_60_consecutive_dates_when_the_clocks_change() {
    // SAFETY: this binary's only test, before anything else reads the env.
    unsafe { std::env::set_var("TZ", "America/New_York") };
    // 2026-03-09 00:30 EDT, after the 23-hour day; 2026-11-01 23:30 EST, at
    // the end of the 25-hour one.
    for (now, today) in [
        (1_773_030_600_000_f64, "2026-03-09"),
        (1_793_593_800_000.0, "2026-11-01"),
    ] {
        assert_eq!(day_key(&Local, now), today);
        let dates: Vec<chrono::NaiveDate> = chart_series(&[], now, 60, &Local)
            .iter()
            .map(|d| d.date.parse().unwrap())
            .collect();
        assert_eq!(dates.len(), 60);
        assert_eq!(dates[59].to_string(), today);
        assert!(
            dates.windows(2).all(|w| w[0].succ_opt() == Some(w[1])),
            "{dates:?}"
        );
    }
}
