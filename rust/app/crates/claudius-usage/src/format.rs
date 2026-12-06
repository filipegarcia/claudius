//! SpendOverview's number and date formats, each as the TS writes it
//! (`fmtUsd`, `fmtAxisUsd`, `trailingDays`, `fmtDay`), and the value axis'
//! ticks as recharts picks them (`getNiceTickValues`). Dates are en-US in
//! the local zone (`toLocale…` with no locale, as the desktop app runs).

use chrono::{Datelike as _, Days, NaiveDate, TimeZone};
use claudius_cost::format::to_fixed;

/// `a`'s shortest round-trip decimal (as `String(a)` and ICU read a double)
/// rounded to `places` decimals, a half going up: `1.005` is `1.01`, where
/// `toFixed` (the exact binary value) says `1.00`. `a` is finite and ≥ 0.
fn round_shortest(a: f64, places: usize) -> String {
    // Rust's `Display` for f64 is the shortest round-trip digits, never in
    // exponent form.
    let s = format!("{a}");
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut digits: Vec<u8> = int
        .bytes()
        .chain(frac.bytes().chain(std::iter::repeat(b'0')).take(places))
        .map(|b| b - b'0')
        .collect();
    if frac.as_bytes().get(places).is_some_and(|b| *b >= b'5') {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, 1);
                break;
            }
            i -= 1;
            if digits[i] == 9 {
                digits[i] = 0;
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let text: String = digits.iter().map(|d| char::from(b'0' + d)).collect();
    let (int, frac) = text.split_at(text.len() - places);
    if places == 0 {
        int.to_owned()
    } else {
        format!("{int}.{frac}")
    }
}

/// `Intl.NumberFormat("en-US", {style: "currency", currency: "USD"})`
/// for a finite value: `$1,234.57` (two places; ICU rounds the shortest
/// decimal of the double half away from zero, so `1.005` is `$1.01`).
pub fn usd_currency(n: f64) -> String {
    let fixed = round_shortest(n.abs(), 2);
    let (int, frac) = fixed.split_once('.').unwrap_or((&fixed, "00"));
    let mut grouped = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let sign = if n < 0.0 && fixed.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        "-"
    } else {
        ""
    };
    format!("{sign}${grouped}.{frac}")
}

/// SpendOverview's `fmtUsd`: `$0.00`, `<$0.01`, else the currency format.
pub fn fmt_usd(n: f64) -> String {
    if n == 0.0 {
        "$0.00".into()
    } else if n < 0.01 {
        "<$0.01".into()
    } else {
        usd_currency(n)
    }
}

/// `Math.round(n)`: the nearest integer, a half going up.
fn js_round(n: f64) -> f64 {
    let f = n.floor();
    if n - f >= 0.5 { f + 1.0 } else { f }
}

/// SpendOverview's `fmtAxisUsd`: the value axis' ticks.
pub fn fmt_axis_usd(n: f64) -> String {
    if n == 0.0 {
        "$0".into()
    } else if n >= 1000.0 {
        format!(
            "${}K",
            to_fixed(n / 1000.0, if n >= 10_000.0 { 0 } else { 1 })
        )
    } else if n < 10.0 {
        format!("${}", to_fixed(n, if n < 1.0 { 2 } else { 1 }))
    } else {
        format!(
            "${}",
            claudius_agent::js::number_to_string(js_round(n) + 0.0)
        )
    }
}

/// `localDayKey(d)`: `YYYY-MM-DD`.
pub fn day_key(d: NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

/// `trailingDays(todayMs, n)`: the `n` local calendar days ending on
/// `today_ms`'s, oldest first (steps dates, not milliseconds).
pub fn trailing_days<Tz: TimeZone>(tz: &Tz, today_ms: f64, n: u32) -> Vec<String> {
    let Some(today) = tz
        .timestamp_millis_opt(today_ms as i64)
        .single()
        .map(|d| d.date_naive())
    else {
        return Vec::new();
    };
    (0..n)
        .rev()
        .filter_map(|i| today.checked_sub_days(Days::new(u64::from(i))))
        .map(day_key)
        .collect()
}

/// `fmtDay(date)`: the tooltip's `Sat, Dec 5` (en-US `{weekday: "short",
/// month: "short", day: "numeric"}`); `Invalid Date` for a key that isn't
/// one.
pub fn fmt_day(date: &str) -> String {
    let mut it = date.split('-').map(|p| p.parse::<i32>().ok());
    let (Some(Some(y)), Some(Some(m)), Some(Some(d))) = (it.next(), it.next(), it.next()) else {
        return "Invalid Date".into();
    };
    let Some(day) = (m >= 1)
        .then(|| NaiveDate::from_ymd_opt(y, 1, 1))
        .flatten()
        .and_then(|first| first.checked_add_months(chrono::Months::new((m - 1) as u32)))
        .and_then(|month| {
            if d >= 1 {
                month.checked_add_days(Days::new((d - 1) as u64))
            } else {
                month.checked_sub_days(Days::new((1 - d) as u64))
            }
        })
    else {
        return "Invalid Date".into();
    };
    const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{}, {} {}",
        WEEKDAYS[day.weekday().num_days_from_monday() as usize],
        MONTHS[day.month0() as usize],
        day.day()
    )
}

// ---- recharts' nice ticks -------------------------------------------------------

/// A decimal `m × 10^e` (decimal.js-light's exact values in the tick math).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dec {
    m: i128,
    e: i32,
}

impl Dec {
    /// `new Decimal(x)`: the shortest round-trip digits of `x`.
    fn of(x: f64) -> Dec {
        let s = format!("{:e}", x.abs());
        let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
        let exp: i32 = exp.parse().unwrap_or(0);
        let (int, frac) = mant.split_once('.').unwrap_or((mant, ""));
        let digits = format!("{int}{frac}");
        let m: i128 = digits.parse().unwrap_or(0);
        Dec {
            m: if x < 0.0 { -m } else { m },
            e: exp - frac.len() as i32,
        }
    }

    /// `toNumber()`.
    fn to_f64(self) -> f64 {
        format!("{}e{}", self.m, self.e).parse().unwrap_or(f64::NAN)
    }

    /// The digits of `|m|`.
    fn digits(self) -> i32 {
        self.m.unsigned_abs().to_string().len() as i32
    }
}

/// `n / d` to 20 significant digits (decimal.js-light's default precision,
/// rounding half up).
fn div_dec(n: Dec, d: Dec) -> Dec {
    if d.m == 0 || n.m == 0 {
        return Dec { m: 0, e: 0 };
    }
    let (mut rem, den) = (n.m.unsigned_abs(), d.m.unsigned_abs());
    let mut e = n.e - d.e;
    let mut q = rem / den;
    rem %= den;
    let sig = |q: u128| if q == 0 { 0 } else { q.to_string().len() };
    // One digit past the 20th, for the rounding.
    while sig(q) < 21 {
        rem *= 10;
        q = q * 10 + rem / den;
        rem %= den;
        e -= 1;
    }
    while sig(q) > 21 {
        q /= 10;
        e += 1;
    }
    let last = q % 10;
    q /= 10;
    e += 1;
    if last >= 5 {
        q += 1;
    }
    let m = q as i128;
    Dec {
        m: if (n.m < 0) != (d.m < 0) { -m } else { m },
        e,
    }
}

/// `n.div(d).toNumber()`.
fn div_to_f64(n: Dec, d: Dec) -> f64 {
    div_dec(n, d).to_f64()
}

/// `getDigitCount(x)`: `floor(log10(|x|)) + 1` (1 for 0).
fn digit_count(x: Dec) -> i32 {
    if x.m == 0 { 1 } else { x.digits() + x.e }
}

/// `getAdaptiveStep(roughStep, true, correctionFactor)`.
fn adaptive_step(rough: Dec, correction: i64) -> Dec {
    if rough.m <= 0 {
        return Dec { m: 0, e: 0 };
    }
    let d = digit_count(rough);
    // stepRatio / stepRatioScale = rough / 10^d / scale, exact.
    let (scale_m, scale_e) = if d != 1 { (5, -2) } else { (1, -1) };
    let ratio = div_to_f64(
        rough,
        Dec {
            m: scale_m,
            e: d + scale_e,
        },
    );
    let amend = ratio.ceil() as i64 + correction;
    // amend × scale × 10^d, then `new Decimal(formatStep.toNumber())`.
    let step = Dec {
        m: i128::from(amend) * scale_m,
        e: d + scale_e,
    };
    Dec::of(step.to_f64())
}

/// recharts' `getNiceTickValues([0, max], tickCount, true)` for the value
/// axis' domain `[0, max]` (`max >= 0`: the stacked spend).
pub fn nice_ticks(max: f64, tick_count: usize) -> Vec<f64> {
    let count = tick_count.max(2) as i64;
    if !max.is_finite() || max < 0.0 {
        return Vec::new();
    }
    if max == 0.0 {
        // `getTickOfSingleValue(0, …)`: 0, 1, 2… from the middle.
        let middle = ((tick_count as i64 - 1) / 2) as f64;
        let mid_index = (tick_count as i64 - 1) / 2;
        return (0..tick_count as i64)
            .map(|i| middle + (i - mid_index) as f64)
            .collect();
    }
    let maxd = Dec::of(max);
    // `calculateStep(0, max, count, true, k)`: 0 is a tick, the rest above.
    let mut correction = 0;
    loop {
        // roughStep = max / (count - 1), to 20 digits.
        let rough = div_dec(
            maxd,
            Dec {
                m: (count - 1).into(),
                e: 0,
            },
        );
        let step = adaptive_step(rough, correction);
        if step.m <= 0 {
            return Vec::new();
        }
        let up = div_to_f64(maxd, step).ceil() as i64;
        let scale_count = up + 1;
        if scale_count > count {
            correction += 1;
            continue;
        }
        let up = up + (count - scale_count);
        // `rangeStep(0, tickMax + 0.1 × step, step)`.
        return (0..=up)
            .map(|k| {
                Dec {
                    m: step.m * i128::from(k),
                    e: step.e,
                }
                .to_f64()
            })
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dec_round_trips() {
        assert_eq!(
            Dec::of(2.0000000000000004),
            Dec {
                m: 20000000000000004,
                e: -16
            }
        );
        assert_eq!(Dec::of(0.55).to_f64(), 0.55);
        assert_eq!(Dec::of(12345.0), Dec { m: 12345, e: 0 });
        assert_eq!(div_to_f64(Dec::of(1.0), Dec::of(3.0)), 1.0 / 3.0);
        assert_eq!(div_to_f64(Dec::of(10.0), Dec::of(4.0)), 2.5);
    }

    #[test]
    fn division_rounds_the_twentieth_digit_half_up() {
        let one = Dec { m: 1, e: 0 };
        // 21 digits ending in 5: up.
        assert_eq!(
            div_dec(
                Dec {
                    m: 100_000_000_000_000_000_005,
                    e: 0
                },
                one
            ),
            Dec {
                m: 10_000_000_000_000_000_001,
                e: 1
            }
        );
        // Ending in 4: down.
        assert_eq!(
            div_dec(
                Dec {
                    m: 100_000_000_000_000_000_004,
                    e: 0
                },
                one
            ),
            Dec {
                m: 10_000_000_000_000_000_000,
                e: 1
            }
        );
        // 2/3 to 20 digits.
        assert_eq!(
            div_dec(Dec { m: 2, e: 0 }, Dec { m: 3, e: 0 }),
            Dec {
                m: 66_666_666_666_666_666_667,
                e: -20
            }
        );
    }
}
