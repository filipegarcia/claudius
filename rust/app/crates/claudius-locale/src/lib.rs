//! Dates, clock times and grouped numbers in the user's language (GF492), as
//! the web page writes them with `toLocaleString()` and an `undefined` locale.
//!
//! Which language that is was asked of Chromium 161 on a Mac (2027-01-02), and
//! Electron takes it the same way: the one its interface is in. It is picked
//! from the system's preferred languages among the ones Chromium ships
//! ([`system`]). The region and "24-Hour Time" in the system settings don't
//! count: English (US) in Germany has AM and PM, and English (Portugal) is
//! written as British English.
//!
//! `locales.json` holds a table for each of those languages, made and checked
//! against `Intl` by `rust/scripts/locale-golden.mjs`: 61 KB in place of ICU's
//! own data. Persian isn't in it (its dates need another calendar), so the
//! next preferred language counts there.
//!
//! [`set`] runs once, in the app's `main`. Everything else, the tests too, is
//! in US English. Money, `toFixed` values, cron texts and `YYYY-MM-DD` keys
//! are the same in every language and don't come through here.

use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

use chrono::{DateTime, Datelike, TimeZone, Timelike};
use serde::Deserialize;

/// `hourCycle`, where a setting asks for one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cycle {
    H12,
    H23,
}

/// What is written: an `Intl.DateTimeFormat` option set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// `toLocaleDateString()`: `12/6/2026`.
    Date,
    /// `Dec 6`.
    Day,
    /// `Dec 6, 2026`.
    DayYear,
    /// `Sun, Dec 6`.
    WeekdayDay,
    /// `toLocaleTimeString()`: `9:05:07 PM`.
    Time,
    /// `toLocaleString()`: `12/6/2026, 9:05:07 PM`.
    DateTime,
    /// `9:05 PM`.
    HourMinute,
    /// `hour: "2-digit"`: `09:05 PM`.
    HourMinute2,
    /// `09:05:07 PM`.
    HourMinuteSecond2,
    /// `Dec 6, 09:05 PM`.
    DayHourMinute,
    /// `Dec 6, 09:05:07 PM`.
    DayHourMinuteSecond,
    /// `Dec 6, 2026, 09:05:07 PM`.
    DayYearTime,
    /// `Sun 9:05 PM`.
    WeekdayTime,
}

/// A clock's patterns: 12 hours, 24 hours.
type Clock = [String; 2];

/// One language's table.
#[derive(Debug, Deserialize)]
pub struct Locale {
    months: [String; 12],
    /// Sunday first.
    weekdays: [String; 7],
    /// AM or PM, by the hour.
    periods: [String; 24],
    /// What its calendar adds to the year.
    year: i32,
    /// Whether the day has 24 hours.
    h23: bool,
    group: String,
    decimal: String,
    minus: String,
    /// The digits from which a number is grouped.
    group_from: usize,
    /// 12,34,567.
    lakh: bool,
    /// Its own 0 to 9.
    digits: Option<String>,
    date: String,
    day: String,
    day_year: String,
    weekday_day: String,
    time: Clock,
    date_time: Clock,
    hour_minute: Clock,
    hour_minute_2: Clock,
    hour_minute_second_2: Clock,
    day_hour_minute: Clock,
    day_hour_minute_second: Clock,
    day_year_time: Clock,
    weekday_time: Clock,
}

static TABLES: LazyLock<HashMap<String, Locale>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("locales.json")).expect("the recorded tables")
});

static CURRENT: OnceLock<&'static Locale> = OnceLock::new();

/// The language everything is written in from now on. Once, before the first
/// text is.
pub fn set(tag: &str) {
    let _ = CURRENT.set(Locale::of(tag));
}

/// The app's language: US English until [`set`].
pub fn current() -> &'static Locale {
    static US: LazyLock<&'static Locale> = LazyLock::new(|| Locale::of("en-US"));
    CURRENT.get().copied().unwrap_or(*US)
}

/// `t` in the app's language.
pub fn format<Tz: TimeZone>(t: &DateTime<Tz>, style: Style) -> String {
    current().format(t, style, None)
}

/// `new Date(ms)` in the app's language; "Invalid Date" for one that isn't.
pub fn at<Tz: TimeZone>(ms: f64, tz: &Tz, style: Style) -> String {
    match instant(ms, tz) {
        Some(t) => format(&t, style),
        None => "Invalid Date".into(),
    }
}

/// `new Date(ms)`, in `tz`.
pub fn instant<Tz: TimeZone>(ms: f64, tz: &Tz) -> Option<DateTime<Tz>> {
    // 8.64e15: the last time a `Date` holds.
    let ms = (ms.abs() <= 8.64e15).then_some(ms.trunc() as i64)?;
    tz.timestamp_millis_opt(ms).single()
}

/// `n.toLocaleString()` in the app's language.
pub fn number(n: f64) -> String {
    current().number(n)
}

impl Locale {
    /// The table for a language tag, as Chromium picks it ([`chromium`]).
    pub fn of(tag: &str) -> &'static Locale {
        let known = chromium(tag).unwrap_or("en-US");
        &TABLES[known]
    }

    fn pattern(&self, style: Style, cycle: Option<Cycle>) -> &str {
        let h23 = cycle.map_or(self.h23, |c| c == Cycle::H23);
        let clocks = match style {
            Style::Date => return &self.date,
            Style::Day => return &self.day,
            Style::DayYear => return &self.day_year,
            Style::WeekdayDay => return &self.weekday_day,
            Style::Time => &self.time,
            Style::DateTime => &self.date_time,
            Style::HourMinute => &self.hour_minute,
            Style::HourMinute2 => &self.hour_minute_2,
            Style::HourMinuteSecond2 => &self.hour_minute_second_2,
            Style::DayHourMinute => &self.day_hour_minute,
            Style::DayHourMinuteSecond => &self.day_hour_minute_second,
            Style::DayYearTime => &self.day_year_time,
            Style::WeekdayTime => &self.weekday_time,
        };
        &clocks[usize::from(h23)]
    }

    /// `t` as `style`, on the language's own clock or on `cycle`'s.
    pub fn format<Tz: TimeZone>(
        &self,
        t: &DateTime<Tz>,
        style: Style,
        cycle: Option<Cycle>,
    ) -> String {
        let t = t.naive_local();
        let hour = t.hour();
        let mut out = String::new();
        let mut rest = self.pattern(style, cycle);
        while let Some((text, after)) = rest.split_once('{') {
            out.push_str(text);
            let (field, after) = after.split_once('}').unwrap_or((after, ""));
            rest = after;
            let n = match field {
                "b" => {
                    out.push_str(&self.months[t.month0() as usize]);
                    continue;
                }
                "E" => {
                    out.push_str(&self.weekdays[t.weekday().num_days_from_sunday() as usize]);
                    continue;
                }
                "p" => {
                    out.push_str(&self.periods[hour as usize]);
                    continue;
                }
                // Before year 1 the era's year, without the era: 0 is 1.
                "y" => match i64::from(t.year()) + i64::from(self.year) {
                    y if y > 0 => y,
                    y => 1 - y,
                },
                "M" | "MM" => t.month().into(),
                "d" | "dd" => t.day().into(),
                "H" | "HH" => hour.into(),
                "h" | "hh" => t.hour12().1.into(),
                "K" | "KK" => (hour % 12).into(),
                "m" | "mm" => t.minute().into(),
                _ => t.second().into(),
            };
            let width = field.len();
            self.push_digits(&mut out, &format!("{n:0width$}"));
        }
        out.push_str(rest);
        out
    }

    fn push_digits(&self, out: &mut String, latin: &str) {
        match &self.digits {
            None => out.push_str(latin),
            Some(own) => out.extend(latin.chars().map(|c| {
                let i = c.to_digit(10).and_then(|i| own.chars().nth(i as usize));
                i.unwrap_or(c)
            })),
        }
    }

    /// `n.toLocaleString()`: grouped, with at most three decimals.
    pub fn number(&self, n: f64) -> String {
        if !n.is_finite() {
            return match n {
                n if n.is_nan() => "NaN".into(),
                n if n < 0. => format!("{}\u{221e}", self.minus),
                _ => "\u{221e}".into(),
            };
        }
        let text = rounded(n.abs());
        let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
        let frac = frac.trim_end_matches('0');
        let mut out = String::new();
        // `Intl` writes -0 and what rounds to it with the sign.
        if n.is_sign_negative() {
            out.push_str(&self.minus);
        }
        let len = int.len();
        for (i, c) in int.char_indices() {
            let left = len - i;
            let starts = match self.lakh {
                true => left == 3 || (left > 3 && (left - 3).is_multiple_of(2)),
                false => left.is_multiple_of(3),
            };
            if i > 0 && starts && len >= self.group_from {
                out.push_str(&self.group);
            }
            self.push_digits(&mut out, c.encode_utf8(&mut [0; 4]));
        }
        if !frac.is_empty() {
            out.push_str(&self.decimal);
            self.push_digits(&mut out, frac);
        }
        out
    }
}

/// `n` with three decimals, a half away from zero in the digits it is written
/// with, as ICU rounds them: 1.0005 is 1.001.
fn rounded(n: f64) -> String {
    let text = n.to_string();
    let Some((int, frac)) = text.split_once('.').filter(|(_, f)| f.len() > 3) else {
        return text;
    };
    let up = frac.as_bytes()[3] >= b'5';
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes().take(3)).collect();
    if up {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                break;
            }
            i -= 1;
            if digits[i] < b'9' {
                digits[i] += 1;
                break;
            }
            digits[i] = b'0';
        }
    }
    let point = digits.len() - 3;
    let text: String = digits.into_iter().map(char::from).collect();
    format!("{}.{}", &text[..point], &text[point..])
}

/// The language of Chromium's that a tag is shown in (`l10n_util.cc`'s
/// `CheckAndResolveLocale`), `None` for one it doesn't have.
pub fn chromium(tag: &str) -> Option<&'static str> {
    let tag = tag.split(['.', '@']).next()?.replace('_', "-");
    let known = |t: &str| {
        let found = TABLES.keys().find(|k| k.eq_ignore_ascii_case(t));
        found.map(String::as_str)
    };
    if let Some(k) = known(&tag) {
        return Some(k);
    }
    let mut parts = tag.split('-');
    let lang = parts.next()?.to_ascii_lowercase();
    let rest: Vec<String> = parts.map(str::to_ascii_lowercase).collect();
    let has = |any: &[&str]| rest.iter().any(|r| any.contains(&r.as_str()));
    match lang.as_str() {
        "en" if has(&["gb", "au", "in", "nz", "za", "ie"]) => Some("en-GB"),
        "en" => Some("en-US"),
        "es" if !rest.is_empty() => Some("es-419"),
        "pt" if rest.is_empty() => Some("pt-BR"),
        "pt" => Some("pt-PT"),
        "zh" if has(&["tw", "hk", "mo", "hant"]) => Some("zh-TW"),
        "zh" => Some("zh-CN"),
        "no" | "nn" => Some("nb"),
        "iw" => Some("he"),
        "in" => Some("id"),
        "tl" => Some("fil"),
        _ => known(&lang),
    }
}

/// The language of Chromium's for the system's preferred ones.
pub fn system() -> String {
    #[cfg(target_os = "macos")]
    {
        mac::pick(&objc2_foundation::NSLocale::preferredLanguages())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let first = sys_locale::get_locales().find_map(|l| chromium(&l));
        first.unwrap_or("en-US").to_owned()
    }
}

#[cfg(target_os = "macos")]
pub mod mac {
    //! Chromium leaves the choice to the system: the first of its languages
    //! that fits the user's, as `NSBundle` finds it.

    use objc2_foundation::{NSArray, NSBundle, NSString};

    pub fn pick(preferred: &NSArray<NSString>) -> String {
        let mut ours: Vec<&str> = super::TABLES.keys().map(String::as_str).collect();
        ours.sort_unstable();
        // The name its bundle has for it, which the match depends on.
        let names = ours.iter().map(|l| match *l {
            "en-US" => NSString::from_str("en"),
            l => NSString::from_str(l),
        });
        let names: Vec<_> = names.collect();
        let names = NSArray::from_retained_slice(&names);
        let found =
            NSBundle::preferredLocalizationsFromArray_forPreferences(&names, Some(preferred));
        match found.firstObject().map(|l| l.to_string()) {
            Some(l) if l != "en" => l,
            _ => "en-US".into(),
        }
    }
}
