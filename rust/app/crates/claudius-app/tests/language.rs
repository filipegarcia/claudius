//! What the app's `main` sets at start (GF492) is what each page writes its
//! dates, clock times and numbers in. One test: the language is the
//! process's, set once. The patterns themselves are claudius-locale's tests.

use chrono::Utc;
use claudius_chat::clock::{ClockOptions, HourCycle, clock_text, message_stamp_in};

/// 2026-12-06T21:05:07Z, a Sunday.
const AT: f64 = 1_796_591_107_000.0;
const DAY: f64 = 86_400_000.0;

#[test]
fn every_page_writes_in_the_language_set_at_start() {
    claudius_locale::set("de-DE");
    let utc = &Utc;
    let long = "6.12.2026, 21:05:07";
    for (page, got, want) in [
        (
            "chat count",
            claudius_chat::text::locale_number(1234.5),
            "1.234,5",
        ),
        ("chat clock", clock_text(21, 5, None), "21:05"),
        (
            "rail run",
            claudius_panels::rows::locale_date_time(AT, utc),
            long,
        ),
        (
            "rail day",
            claudius_panels::rows::short_month_day(AT, utc),
            "6. Dez.",
        ),
        (
            "rail reset",
            claudius_panels::usage::format_reset(AT / 1000., utc),
            "So., 21:05",
        ),
        (
            "schedule",
            claudius_schedule::types::locale_string(utc, AT),
            long,
        ),
        (
            "cost",
            claudius_cost::format::locale_date(utc, AT),
            "6.12.2026",
        ),
        (
            "assets",
            claudius_assets::types::locale_string(utc, AT),
            long,
        ),
        (
            "memory",
            claudius_memory::types::locale_date(utc, AT),
            "6.12.2026",
        ),
        (
            "community",
            claudius_community::types::format_time(AT + 2. * DAY, AT, utc),
            "6. Dez., 21:05",
        ),
        (
            "denials",
            claudius_permissions::types::denial_time(Some(AT), utc),
            "21:05",
        ),
        (
            "snooze",
            claudius_status::notify::locale_time(AT, utc),
            "21:05:07",
        ),
        (
            "usage",
            claudius_usage::format::fmt_day("2026-12-06"),
            "So., 6. Dez.",
        ),
        (
            "releases",
            claudius_release_notes::page::format_release_date_at("2026-12-06T12:00:00Z", 0),
            "6. Dez. 2026",
        ),
        (
            "plugins",
            claudius_plugins::types::to_locale_string(12345.),
            "12.345",
        ),
        (
            "settings",
            claudius_settings::auto_compact::locale_int(100_000.),
            "100.000",
        ),
        (
            "context",
            claudius_overlays::context::locale_number(200_000.),
            "200.000",
        ),
        (
            "diff rows",
            claudius_git::diff::format_row_count(2000),
            "2.000",
        ),
    ] {
        assert_eq!(got, want, "{page}");
    }
    // The clock setting still decides between AM / PM and 24 hours.
    let twelve = ClockOptions {
        hour_cycle: Some(HourCycle::H12),
        ..ClockOptions::default()
    };
    let stamp = message_stamp_in(AT, AT + DAY, false, &twelve, utc);
    assert_eq!(stamp.as_deref(), Some("6. Dez., 09:05 PM"));
}
