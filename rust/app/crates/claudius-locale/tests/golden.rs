//! The recorded `Intl` output (`rust/scripts/locale-golden.mjs`): every style
//! on every clock, in five languages.

use chrono::{FixedOffset, Utc};
use claudius_locale::{Cycle, Locale, Style, at, chromium, number};
use serde_json::Value;

const STYLES: [(&str, Style); 13] = [
    ("date", Style::Date),
    ("day", Style::Day),
    ("day_year", Style::DayYear),
    ("weekday_day", Style::WeekdayDay),
    ("time", Style::Time),
    ("date_time", Style::DateTime),
    ("hour_minute", Style::HourMinute),
    ("hour_minute_2", Style::HourMinute2),
    ("hour_minute_second_2", Style::HourMinuteSecond2),
    ("day_hour_minute", Style::DayHourMinute),
    ("day_hour_minute_second", Style::DayHourMinuteSecond),
    ("day_year_time", Style::DayYearTime),
    ("weekday_time", Style::WeekdayTime),
];

#[test]
fn every_style_is_what_intl_writes() {
    let golden: Value = serde_json::from_str(include_str!("fixtures/locale_golden.json")).unwrap();
    let mut seen = 0;
    for of in golden.as_array().unwrap() {
        let tag = of["locale"].as_str().unwrap();
        let locale = Locale::of(tag);
        for n in of["numbers"].as_array().unwrap() {
            assert_eq!(locale.number(n[0].as_f64().unwrap()), n[1], "{tag} {n}");
        }
        for row in of["dates"].as_array().unwrap() {
            let tz = FixedOffset::east_opt(row["offset"].as_i64().unwrap() as i32).unwrap();
            let t = claudius_locale::instant(row["ms"].as_f64().unwrap(), &tz).unwrap();
            for (name, style) in STYLES {
                let want = match &row[name] {
                    Value::Array(all) => all.clone(),
                    one => vec![one.clone()],
                };
                let cycles = [None, Some(Cycle::H12), Some(Cycle::H23)];
                for (want, cycle) in want.iter().zip(cycles) {
                    let got = locale.format(&t, style, cycle);
                    assert_eq!(got, *want, "{tag} {name} {cycle:?}");
                    seen += 1;
                }
            }
        }
    }
    // Five languages, eight times, four dates and nine clocks three ways.
    assert_eq!(seen, 5 * 8 * (4 + 9 * 3));
}

#[test]
fn the_app_writes_us_english_until_it_is_told() {
    assert_eq!(number(1_234_567.0), "1,234,567");
    assert_eq!(
        at(1_796_591_107_000.0, &Utc, Style::DateTime),
        "12/6/2026, 9:05:07 PM"
    );
    assert_eq!(at(f64::NAN, &Utc, Style::Date), "Invalid Date");
}

#[test]
fn other_scripts_and_groupings() {
    assert_eq!(Locale::of("hi").number(1_234_567.0), "12,34,567");
    assert_eq!(Locale::of("es").number(1234.0), "1234");
    assert_eq!(Locale::of("mr").number(10.5), "\u{967}\u{966}.\u{96b}");
    assert_eq!(Locale::of("sv").number(-1.0), "\u{2212}1");
    let t = claudius_locale::instant(1_796_591_107_000.0, &Utc).unwrap();
    let thai = Locale::of("th").format(&t, Style::Date, None);
    assert_eq!(thai, "6/12/2569");
}

/// What Chromium 161 answered for the system language (2027-01-02).
const PICKED: [(&str, &str); 14] = [
    ("en-PT", "en-GB"),
    ("en-US", "en-US"),
    ("en-GB", "en-GB"),
    ("pt-PT", "pt-PT"),
    ("pt-BR", "pt-BR"),
    ("de-AT", "de"),
    ("es-MX", "es-419"),
    ("zh-Hant-HK", "zh-TW"),
    ("ja-JP", "ja"),
    ("en-IN", "en-GB"),
    ("en-CA", "en-US"),
    ("en-DE", "en-GB"),
    ("nn-NO", "nb"),
    ("xx", "en-US"),
];

#[cfg(target_os = "macos")]
#[test]
fn the_systems_language_is_chromiums_choice() {
    use objc2_foundation::{NSArray, NSString};
    for (system, want) in PICKED {
        let preferred = NSArray::from_retained_slice(&[NSString::from_str(system)]);
        assert_eq!(claudius_locale::mac::pick(&preferred), want, "{system}");
    }
    let galician = ["gl-ES", "pt-PT"].map(NSString::from_str);
    let galician = NSArray::from_retained_slice(&galician);
    assert_eq!(claudius_locale::mac::pick(&galician), "pt-PT");
}

/// Elsewhere by Chromium's own rules, which don't know British-style English
/// outside the countries they name.
#[test]
fn a_language_tag_picks_the_same() {
    for (tag, want) in PICKED {
        if !["en-PT", "en-DE", "xx"].contains(&tag) {
            assert_eq!(chromium(tag), Some(want), "{tag}");
        }
    }
    assert_eq!(chromium("pt_PT.UTF-8"), Some("pt-PT"));
    assert_eq!(chromium("C"), None);
}

/// `new Date(-62188948800000).toLocaleDateString("en-US")` is year 2: the
/// era isn't written.
#[test]
fn a_year_before_the_first_is_its_eras() {
    let t = claudius_locale::instant(-62_188_948_800_000.0, &Utc).unwrap();
    assert_eq!(claudius_locale::format(&t, Style::Date), "4/24/2");
}
