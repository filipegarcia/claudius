//! GF107: the daily chart where the clocks change. Alone in its binary: it
//! sets the process's `TZ`.

use chrono::{FixedOffset, MappedLocalTime, NaiveDate, NaiveDateTime, TimeZone};
use claudius_cost::format::{chart_series, day_key};

/// New York in 2026, on every platform: EDT from 2026-03-08 07:00 UTC to
/// 2026-11-01 06:00 UTC, else EST.
#[derive(Clone)]
struct NewYork2026;

impl TimeZone for NewYork2026 {
    type Offset = FixedOffset;

    fn from_offset(_: &FixedOffset) -> Self {
        NewYork2026
    }

    fn offset_from_local_date(&self, local: &NaiveDate) -> MappedLocalTime<FixedOffset> {
        self.offset_from_local_datetime(&local.and_hms_opt(0, 0, 0).unwrap())
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> MappedLocalTime<FixedOffset> {
        let fits = |hours: i32| {
            let offset = FixedOffset::west_opt(hours * 3600).unwrap();
            (self.offset_from_utc_datetime(&(*local - offset)) == offset).then_some(offset)
        };
        match (fits(4), fits(5)) {
            (Some(edt), Some(est)) => MappedLocalTime::Ambiguous(edt, est),
            (Some(one), None) | (None, Some(one)) => MappedLocalTime::Single(one),
            (None, None) => MappedLocalTime::None,
        }
    }

    fn offset_from_utc_date(&self, utc: &NaiveDate) -> FixedOffset {
        self.offset_from_utc_datetime(&utc.and_hms_opt(0, 0, 0).unwrap())
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
        let at = |month, day, hour| {
            let date = NaiveDate::from_ymd_opt(2026, month, day).unwrap();
            date.and_hms_opt(hour, 0, 0).unwrap()
        };
        let edt = (at(3, 8, 7)..at(11, 1, 6)).contains(utc);
        FixedOffset::west_opt(if edt { 4 } else { 5 } * 3600).unwrap()
    }
}

fn check<Tz: TimeZone>(tz: &Tz) {
    // 2026-03-09 00:30 EDT, after the 23-hour day; 2026-11-01 23:30 EST, at
    // the end of the 25-hour one.
    for (now, today) in [
        (1_773_030_600_000_f64, "2026-03-09"),
        (1_793_593_800_000.0, "2026-11-01"),
    ] {
        assert_eq!(day_key(tz, now), today);
        let dates: Vec<NaiveDate> = chart_series(&[], now, 60, tz)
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

#[test]
fn the_chart_has_60_consecutive_dates_when_the_clocks_change() {
    check(&NewYork2026);
    // The page's own zone. Unix only: on Windows `Local` is the system's
    // setting, whatever `TZ` says.
    #[cfg(unix)]
    {
        // SAFETY: this binary's only test, before anything else reads the env.
        unsafe { std::env::set_var("TZ", "America/New_York") };
        check(&chrono::Local);
    }
}
