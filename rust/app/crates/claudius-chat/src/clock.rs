//! Clock formatting options (`lib/shared/time-format.ts`,
//! `lib/client/format-message-time.ts`) shared between the transcript's
//! timestamps (U22f4a3) and the status line's done time (U09c). No GPUI.

use claudius_agent::js;
use serde_json::Value;

/// `ClockOptions.hourCycle` (time-format.ts:20).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HourCycle {
    /// `"h12"`: `9:05 PM` (or `09:05 PM` in bubble stamps).
    H12,
    /// `"h23"`: `21:05`, midnight `00:05`.
    H23,
}

/// `ClockOptions` (time-format.ts:12): the `timeFormat` / `timeZone`
/// settings resolved; the default is the locale's clock in the local zone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClockOptions {
    pub hour_cycle: Option<HourCycle>,
    /// A zone [`is_valid_time_zone`] accepted, trimmed.
    pub time_zone: Option<String>,
}

/// ICU's legacy three-letter ids that the tz database doesn't have, which
/// `Intl.DateTimeFormat` still takes, and the zone each names.
const ICU_LEGACY_IDS: [(&str, &str); 25] = [
    ("ACT", "Australia/Darwin"),
    ("AET", "Australia/Sydney"),
    ("AGT", "America/Argentina/Buenos_Aires"),
    ("ART", "Africa/Cairo"),
    ("AST", "America/Anchorage"),
    ("BET", "America/Sao_Paulo"),
    ("BST", "Asia/Dhaka"),
    ("CAT", "Africa/Harare"),
    ("CNT", "America/St_Johns"),
    ("CST", "America/Chicago"),
    ("CTT", "Asia/Shanghai"),
    ("EAT", "Africa/Addis_Ababa"),
    ("ECT", "Europe/Paris"),
    ("IET", "America/Indiana/Indianapolis"),
    ("IST", "Asia/Kolkata"),
    ("JST", "Asia/Tokyo"),
    ("MIT", "Pacific/Apia"),
    ("NET", "Asia/Yerevan"),
    ("NST", "Pacific/Auckland"),
    ("PLT", "Asia/Karachi"),
    ("PNT", "America/Phoenix"),
    ("PRT", "America/Puerto_Rico"),
    ("PST", "America/Los_Angeles"),
    ("SST", "Pacific/Guadalcanal"),
    ("VST", "Asia/Ho_Chi_Minh"),
];

/// An offset zone as ECMA-402 takes it: `±HH`, `±HHMM` or `±HH:MM`, the
/// hours 00–23 and the minutes 00–59; seconds east of UTC.
fn offset_zone(tz: &str) -> Option<i32> {
    let b = tz.as_bytes();
    let sign = match b.first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits = |s: &[u8]| -> Option<i32> {
        (s.len() == 2 && s.iter().all(u8::is_ascii_digit))
            .then(|| i32::from(s[0] - b'0') * 10 + i32::from(s[1] - b'0'))
    };
    let rest = &b[1..];
    let (h, m) = match rest.len() {
        2 => (digits(rest)?, 0),
        4 => (digits(&rest[..2])?, digits(&rest[2..])?),
        5 if rest[2] == b':' => (digits(&rest[..2])?, digits(&rest[3..])?),
        _ => return None,
    };
    (h <= 23 && m <= 59).then_some(sign * (h * 3600 + m * 60))
}

/// The zone `Intl.DateTimeFormat` resolves `tz` to: an offset, an IANA
/// zone or link (ASCII case-insensitive, from the system's tz database or,
/// for a link it lacks, the bundled one: `claudius_core::iana_tz`),
/// or one of ICU's legacy ids. `Factory` and `Etc/Unknown` aren't zones.
pub fn time_zone(tz: &str) -> Option<jiff::tz::TimeZone> {
    if let Some(secs) = offset_zone(tz) {
        return jiff::tz::Offset::from_seconds(secs)
            .ok()
            .map(jiff::tz::TimeZone::fixed);
    }
    let lower = tz.to_ascii_lowercase();
    if lower == "factory" || lower == "etc/unknown" || tz.is_empty() {
        return None;
    }
    if let Some((_, iana)) = ICU_LEGACY_IDS.iter().find(|(id, _)| *id == tz) {
        return claudius_core::iana_tz::get(iana);
    }
    claudius_core::iana_tz::get(tz)
}

/// `isValidTimeZone(tz)` (time-format.ts:31).
pub fn is_valid_time_zone(tz: &str) -> bool {
    time_zone(tz).is_some()
}

/// `resolveClockOptions(timeFormat, timeZone)` (time-format.ts:58): the
/// hour cycle from `"12-hour"` / `"24-hour"` / `"24-hour-utc"` (any other
/// value, a strftime pattern included, follows the locale), and a valid
/// trimmed `timeZone` unless `"24-hour-utc"` already forced UTC.
pub fn resolve_clock_options(
    time_format: Option<&Value>,
    time_zone: Option<&Value>,
) -> ClockOptions {
    let mut out = ClockOptions::default();
    match time_format.and_then(Value::as_str) {
        Some("12-hour") => out.hour_cycle = Some(HourCycle::H12),
        Some("24-hour") => out.hour_cycle = Some(HourCycle::H23),
        Some("24-hour-utc") => {
            out.hour_cycle = Some(HourCycle::H23);
            out.time_zone = Some("UTC".into());
        }
        _ => {}
    }
    if out.time_zone.is_none()
        && let Some(tz) = time_zone.and_then(Value::as_str)
    {
        let tz = js::trim(tz);
        if !tz.is_empty() && is_valid_time_zone(tz) {
            out.time_zone = Some(tz.to_owned());
        }
    }
    out
}

/// The clock's text for an hour and minute (`Intl.DateTimeFormat([], {
/// hour: "numeric", minute: "2-digit", hourCycle })` in en-US): `h:mm AM`
/// on the 12-hour clock (the locale's), `HH:mm` on the 24-hour one.
pub fn clock_text(hour: u32, minute: u32, cycle: Option<HourCycle>) -> String {
    match cycle {
        Some(HourCycle::H23) => format!("{hour:02}:{minute:02}"),
        Some(HourCycle::H12) | None => {
            let h = match hour % 12 {
                0 => 12,
                h => h,
            };
            let ap = if hour < 12 { "AM" } else { "PM" };
            format!("{h}:{minute:02} {ap}")
        }
    }
}

/// `new Date(at)` is a valid date: finite and within ±8.64e15 ms.
fn js_date_ok(at_ms: f64) -> bool {
    at_ms.is_finite() && at_ms.abs() <= 8.64e15
}

/// The wall clock's hour and minute at `ms` with the zone `offset_secs`
/// east of UTC.
fn hour_minute(ms: i64, offset_secs: i64) -> (u32, u32) {
    let t = (ms.div_euclid(1000) + offset_secs).rem_euclid(86_400);
    ((t / 3600) as u32, (t % 3600 / 60) as u32)
}

/// `formatClockTime(at, opts)` (format-message-time.ts:145): `None` for a
/// stamp that isn't a valid date; in `opts.timeZone` when set, else in
/// `local`. A date past what the zone libraries reach (JS dates run to
/// year 275760) takes the zone's offset at their last instant.
pub fn format_clock_time<Tz: chrono::TimeZone>(
    at_ms: f64,
    opts: &ClockOptions,
    local: &Tz,
) -> Option<String> {
    use chrono::Offset as _;
    if !js_date_ok(at_ms) {
        return None;
    }
    // `new Date(x)` truncates toward zero (TimeClip).
    let ms = at_ms.trunc() as i64;
    let offset = if let Some(tz) = opts.time_zone.as_deref().and_then(time_zone) {
        let ts = jiff::Timestamp::from_millisecond(ms).unwrap_or(if ms < 0 {
            jiff::Timestamp::MIN
        } else {
            jiff::Timestamp::MAX
        });
        i64::from(tz.to_offset(ts).seconds())
    } else {
        let edge = if ms < 0 {
            chrono::NaiveDateTime::MIN
        } else {
            chrono::NaiveDateTime::MAX
        };
        let off = match local.timestamp_millis_opt(ms).single() {
            Some(at) => at.offset().fix(),
            None => local.offset_from_utc_datetime(&edge).fix(),
        };
        i64::from(off.local_minus_utc())
    };
    let (h, m) = hour_minute(ms, offset);
    Some(clock_text(h, m, opts.hour_cycle))
}

// ------------------------------------------------------ message timestamps

/// Converts `at_ms` into wall-clock time in `opts.time_zone` when valid,
/// falling back to `local`.
fn to_fixed_offset<Tz: chrono::TimeZone>(
    at_ms: f64,
    opts: &ClockOptions,
    local: &Tz,
) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    use chrono::{Offset as _, TimeZone as _};
    if !js_date_ok(at_ms) {
        return None;
    }
    let ms = at_ms.trunc() as i64;
    if let Some(tz) = opts.time_zone.as_deref().and_then(time_zone) {
        let ts = jiff::Timestamp::from_millisecond(ms).ok()?;
        let off_secs = tz.to_offset(ts).seconds();
        let fixed = chrono::FixedOffset::east_opt(off_secs)?;
        return fixed.timestamp_millis_opt(ms).single();
    }
    let at = local.timestamp_millis_opt(ms).single()?;
    Some(at.with_timezone(&at.offset().fix()))
}

fn time_fmt(cycle: Option<HourCycle>, seconds: bool) -> &'static str {
    match (cycle, seconds) {
        (Some(HourCycle::H23), true) => "%H:%M:%S",
        (Some(HourCycle::H23), false) => "%H:%M",
        (Some(HourCycle::H12) | None, true) => "%I:%M:%S %p",
        (Some(HourCycle::H12) | None, false) => "%I:%M %p",
    }
}

/// `formatMessageTime`'s `short` / `shortWithSeconds` (format-message-time.ts:121)
/// in en-US, using `opts` (`hourCycle` / `timeZone`) with `local` as fallback.
/// Same-day comparison happens in the target zone so an explicit `timeZone`
/// never omits the date when the local date differs from the target zone's.
pub fn message_stamp_in<Tz: chrono::TimeZone>(
    at_ms: f64,
    now_ms: f64,
    seconds: bool,
    opts: &ClockOptions,
    local: &Tz,
) -> Option<String> {
    let at = to_fixed_offset(at_ms, opts, local)?;
    let now = to_fixed_offset(now_ms, opts, local)?;
    let time = time_fmt(opts.hour_cycle, seconds);
    let fmt = if at.date_naive() == now.date_naive() {
        time.to_owned()
    } else {
        format!("%b %-d, {time}")
    };
    Some(at.format(&fmt).to_string())
}

/// `formatMessageTime`'s `full` (format-message-time.ts:135) in en-US,
/// using `opts` (`hourCycle` / `timeZone`) with `local` as fallback.
pub fn message_full_stamp_in<Tz: chrono::TimeZone>(
    at_ms: f64,
    opts: &ClockOptions,
    local: &Tz,
) -> Option<String> {
    let at = to_fixed_offset(at_ms, opts, local)?;
    let time = time_fmt(opts.hour_cycle, true);
    Some(at.format(&format!("%b %-d, %Y, {time}")).to_string())
}

/// [`message_stamp_in`] with [`chrono::Local`] as the fallback zone.
pub fn message_stamp(
    at_ms: f64,
    now_ms: f64,
    seconds: bool,
    opts: &ClockOptions,
) -> Option<String> {
    message_stamp_in(at_ms, now_ms, seconds, opts, &chrono::Local)
}

/// [`message_full_stamp_in`] with [`chrono::Local`] as the fallback zone.
pub fn message_full_stamp(at_ms: f64, opts: &ClockOptions) -> Option<String> {
    message_full_stamp_in(at_ms, opts, &chrono::Local)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-01-15T14:05:09.000Z (winter: EST = UTC-5, so 09:05:09 AM in New York)
    const WINTER_MS: f64 = 1_768_485_909_000.0;
    // 2026-07-15T01:30:05.000Z (summer: EDT = UTC-4, so Jul 14 21:30:05 / 09:30:05 PM in New York)
    const SUMMER_MS: f64 = 1_784_079_005_000.0;

    #[test]
    fn hour_cycle_12h_vs_24h_in_utc() {
        let h12 = ClockOptions {
            hour_cycle: Some(HourCycle::H12),
            time_zone: Some("UTC".into()),
        };
        let h23 = ClockOptions {
            hour_cycle: Some(HourCycle::H23),
            time_zone: Some("UTC".into()),
        };

        // Same day
        assert_eq!(
            message_stamp_in(WINTER_MS, WINTER_MS + 60_000.0, false, &h12, &chrono::Utc).as_deref(),
            Some("02:05 PM")
        );
        assert_eq!(
            message_stamp_in(WINTER_MS, WINTER_MS + 60_000.0, false, &h23, &chrono::Utc).as_deref(),
            Some("14:05")
        );
        assert_eq!(
            message_stamp_in(WINTER_MS, WINTER_MS + 60_000.0, true, &h12, &chrono::Utc).as_deref(),
            Some("02:05:09 PM")
        );
        assert_eq!(
            message_stamp_in(WINTER_MS, WINTER_MS + 60_000.0, true, &h23, &chrono::Utc).as_deref(),
            Some("14:05:09")
        );

        // Full stamp
        assert_eq!(
            message_full_stamp_in(WINTER_MS, &h12, &chrono::Utc).as_deref(),
            Some("Jan 15, 2026, 02:05:09 PM")
        );
        assert_eq!(
            message_full_stamp_in(WINTER_MS, &h23, &chrono::Utc).as_deref(),
            Some("Jan 15, 2026, 14:05:09")
        );

        // Other day
        let three_days_later = WINTER_MS + 3.0 * 86_400_000.0;
        assert_eq!(
            message_stamp_in(WINTER_MS, three_days_later, false, &h12, &chrono::Utc).as_deref(),
            Some("Jan 15, 02:05 PM")
        );
        assert_eq!(
            message_stamp_in(WINTER_MS, three_days_later, false, &h23, &chrono::Utc).as_deref(),
            Some("Jan 15, 14:05")
        );
        assert_eq!(
            message_stamp_in(WINTER_MS, three_days_later, true, &h23, &chrono::Utc).as_deref(),
            Some("Jan 15, 14:05:09")
        );
    }

    #[test]
    fn explicit_iana_timezone_and_same_day_in_target_zone() {
        let ny_24 = ClockOptions {
            hour_cycle: Some(HourCycle::H23),
            time_zone: Some("America/New_York".into()),
        };
        let ny_12 = ClockOptions {
            hour_cycle: Some(HourCycle::H12),
            time_zone: Some("America/New_York".into()),
        };

        // Winter (EST = UTC-5): 14:05:09Z -> 09:05:09 AM
        assert_eq!(
            message_stamp_in(WINTER_MS, WINTER_MS, false, &ny_12, &chrono::Utc).as_deref(),
            Some("09:05 AM")
        );
        assert_eq!(
            message_stamp_in(WINTER_MS, WINTER_MS, false, &ny_24, &chrono::Utc).as_deref(),
            Some("09:05")
        );
        assert_eq!(
            message_full_stamp_in(WINTER_MS, &ny_24, &chrono::Utc).as_deref(),
            Some("Jan 15, 2026, 09:05:09")
        );

        // Summer (EDT = UTC-4): 2026-07-15T01:30:05Z is Jul 14 21:30:05 in NY.
        // `now` = 2026-07-15T05:00:00Z is Jul 15 01:00:00 in NY (next day in NY,
        // even though both are Jul 15 in UTC!).
        let now_next_ny_day = SUMMER_MS + 3.5 * 3_600_000.0;
        assert_eq!(
            message_stamp_in(SUMMER_MS, now_next_ny_day, false, &ny_24, &chrono::Utc).as_deref(),
            Some("Jul 14, 21:30")
        );
        // Same NY day: 2026-07-15T02:00:00Z is Jul 14 22:00 in NY.
        let now_same_ny_day = SUMMER_MS + 1_800_000.0;
        assert_eq!(
            message_stamp_in(SUMMER_MS, now_same_ny_day, false, &ny_24, &chrono::Utc).as_deref(),
            Some("21:30")
        );
    }

    #[test]
    fn invalid_timezone_falls_back_to_local() {
        let local_tz = chrono::FixedOffset::east_opt(2 * 3600).unwrap(); // UTC+2
        let invalid = ClockOptions {
            hour_cycle: Some(HourCycle::H23),
            time_zone: Some("Mars/Olympus_Mons".into()),
        };
        // 14:05:09Z + 2h = 16:05:09
        assert_eq!(
            message_stamp_in(WINTER_MS, WINTER_MS, false, &invalid, &local_tz).as_deref(),
            Some("16:05")
        );
        assert_eq!(
            message_full_stamp_in(WINTER_MS, &invalid, &local_tz).as_deref(),
            Some("Jan 15, 2026, 16:05:09")
        );
    }

    #[test]
    fn non_finite_inputs_return_none() {
        let opts = ClockOptions {
            hour_cycle: Some(HourCycle::H23),
            time_zone: Some("UTC".into()),
        };
        assert_eq!(
            message_stamp_in(f64::NAN, WINTER_MS, false, &opts, &chrono::Utc),
            None
        );
        assert_eq!(
            message_stamp_in(f64::INFINITY, WINTER_MS, false, &opts, &chrono::Utc),
            None
        );
        assert_eq!(message_full_stamp_in(f64::NAN, &opts, &chrono::Utc), None);
    }
}
