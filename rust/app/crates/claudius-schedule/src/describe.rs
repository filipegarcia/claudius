//! `describeCron` from `lib/shared/cron.ts`:
//!
//! ```ts
//! export function describeCron(cron: string): string {
//!   try {
//!     if (hasOverRangeStep(cron)) {
//!       const normalized = CronExpressionParser.parse(cron).stringify();
//!       return cronstrue.toString(normalized, { use24HourTimeFormat: false });
//!     }
//!     return cronstrue.toString(cron, { use24HourTimeFormat: false });
//!   } catch {
//!     return "invalid expression";
//!   }
//! }
//! ```
//!
//! CC 2.1.334 parity: a minute step over 59 or an hour step over 23
//! (`*/90 * * * *`, `0 */30 * * *`) only fires at the field's start value,
//! so such an expression is described in cron-parser's normalized form
//! (`0 * * * *`, "Every hour"; [`claudius_core::cron::stringify`]), not as
//! written ("Every 90 minutes").
//!
//! A port of cronstrue 3.14.0 (`node_modules/cronstrue/dist/cronstrue.js`):
//! `CronParser` (parse, extractParts, normalize, validate), `RangeValidator`
//! and `ExpressionDescriptor` with the English locale, under the options
//! `describeCron` runs with: `throwExceptionOnParseError` (every throw becomes
//! `"invalid expression"`), `verbose: false`, `dayOfWeekStartIndexZero`,
//! `monthStartIndexZero: false`, `trimHoursLeadingZero: false`,
//! `logicalAndDayFields: false`, 12-hour times.
//!
//! The JS semantics that reach the text are kept: `parseInt` and `Number`
//! parsing, `undefined`, `null` and `NaN` landing in the description, the
//! number-to-string rules, `new Date(y, 1)` mapping years 0..=99 to 19xx,
//! and V8's `Array.prototype.sort` with cronstrue's `a - b` comparator, which
//! is no total order once a list mixes numbers and text.
//!
//! No regex is built from input, and none is compiled at all: cronstrue's
//! few fixed patterns are hand-written scanners here.

use claudius_core::cron;

/// What `describeCron` returns when cronstrue throws.
pub const INVALID_EXPRESSION: &str = "invalid expression";

/// `describeCron(cron)`: cronstrue's English description of `cron` (of
/// its normalized form when a step is over range), or
/// [`INVALID_EXPRESSION`].
pub fn describe_cron(cron: &str) -> String {
    describe(cron, cron::stringify)
}

/// [`describe_cron`] with the `Math.random()` that seeds cron-parser's `H`
/// pinned to `random` (an over-range `H/90` normalizes to a random minute).
#[doc(hidden)]
pub fn describe_cron_seeded(cron: &str, random: f64) -> String {
    describe(cron, |c| cron::stringify_seeded(c, random))
}

/// `describeCron`, `stringify` standing for
/// `CronExpressionParser.parse(cron).stringify()`.
fn describe(cron: &str, stringify: impl FnOnce(&str) -> Result<String, String>) -> String {
    let description = if has_over_range_step(cron) {
        stringify(cron)
            .map_err(|_| Invalid)
            .and_then(|normalized| full_description(&normalized))
    } else {
        full_description(cron)
    };
    description.unwrap_or_else(|Invalid| INVALID_EXPRESSION.to_string())
}

/// `hasOverRangeStep`: whether the minute field steps by more than 59 or
/// the hour field by more than 23. The fields are `cron.trim().split(/\s+/)`,
/// six of them meaning a leading seconds field.
fn has_over_range_step(cron: &str) -> bool {
    let trimmed = js_trim(cron);
    let fields: Vec<&str> = if trimmed.is_empty() {
        vec![""]
    } else {
        trimmed
            .split(is_js_space)
            .filter(|f| !f.is_empty())
            .collect()
    };
    let offset = usize::from(fields.len() == 6);
    over_step(fields.get(offset).copied(), 59.0) || over_step(fields.get(offset + 1).copied(), 23.0)
}

/// `hasOverRangeStep`'s `overStep`: some `,` part ends in `/` and digits
/// (`/\/(\d+)$/`) whose `Number` is over `max`.
fn over_step(field: Option<&str>, max: f64) -> bool {
    field.is_some_and(|field| {
        !field.is_empty()
            && field.split(',').any(|part| {
                let head = part.trim_end_matches(|c: char| c.is_ascii_digit());
                let step = &part[head.len()..];
                !step.is_empty()
                    && head.ends_with('/')
                    && step.parse::<f64>().is_ok_and(|n| n > max)
            })
    })
}

/// A throw from cronstrue's parser or validator.
#[derive(Debug)]
struct Invalid;

type Parse<T> = Result<T, Invalid>;

/// `ExpressionDescriptor.prototype.getFullDescription`.
fn full_description(expression: &str) -> Parse<String> {
    let parts = match parse(expression)? {
        // `i18n.atReboot()`.
        Parsed::Reboot => return Ok("Run once, at startup".to_string()),
        Parsed::Parts(parts) => parts,
    };
    let d = Descriptor { p: parts };
    let mut description = d.time_of_day();
    description += &d.day_of_month();
    description += &d.day_of_week();
    description += &d.month();
    description += &d.year();
    let description = transform_verbosity(description);
    // `description.charAt(0).toLocaleUpperCase() + description.substr(1)`:
    // past validation the text is ASCII.
    let mut chars = description.chars();
    Ok(match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    })
}

/// `ExpressionDescriptor.prototype.transformVerbosity` with `verbose: false`
/// (the English locale has no `conciseVerbosityReplacements`).
fn transform_verbosity(description: String) -> String {
    let mut d = description
        .replace(", every minute", "")
        .replace(", every hour", "")
        .replace(", every day", "");
    // `/\, ?$/`
    if d.ends_with(", ") {
        d.truncate(d.len() - 2);
    } else if d.ends_with(',') {
        d.truncate(d.len() - 1);
    }
    d
}

// ---------------------------------------------------------------------------
// CronParser
// ---------------------------------------------------------------------------

/// What `CronParser.prototype.parse` returns: `@reboot`, or the seven parts
/// (seconds, minutes, hours, day of month, month, day of week, year).
enum Parsed {
    Reboot,
    Parts([String; 7]),
}

/// `CronParser.prototype.parse`.
fn parse(expression: &str) -> Parse<Parsed> {
    if expression == "@reboot" {
        return Ok(Parsed::Reboot);
    }
    let mut parts = if expression.starts_with('@') {
        extract_parts(expression, parse_special(expression)?)?
    } else {
        extract_parts(expression, expression)?
    };
    normalize(&mut parts)?;
    validate(&parts)?;
    Ok(Parsed::Parts(parts))
}

/// `CronParser.prototype.parseSpecial`: an exact, case-sensitive lookup.
fn parse_special(expression: &str) -> Parse<&'static str> {
    Ok(match expression {
        "@yearly" | "@annually" => "0 0 1 1 *",
        "@monthly" => "0 0 1 * *",
        "@weekly" => "0 0 * * 0",
        "@daily" | "@midnight" => "0 0 * * *",
        "@hourly" => "0 * * * *",
        "@reboot" => "@reboot",
        _ => return Err(Invalid),
    })
}

/// `CronParser.prototype.extractParts`. `original` is `this.expression`
/// (its emptiness check), `expression` the text split (a special's
/// replacement).
fn extract_parts(original: &str, expression: &str) -> Parse<[String; 7]> {
    if original.is_empty() {
        return Err(Invalid);
    }
    // `expression.trim().split(/[ ]+/)`: spaces only, so tabs stay inside
    // a part (and fail validation).
    let trimmed = js_trim(expression);
    let mut parsed: Vec<String> = if trimmed.is_empty() {
        vec![String::new()]
    } else {
        trimmed
            .split(' ')
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    };
    for part in &mut parsed {
        if part.contains(',') {
            *part = sort_list(part);
        }
    }
    match parsed.len() {
        5 => {
            parsed.insert(0, String::new());
            parsed.push(String::new());
        }
        6 => {
            // `/\d{4}$/.test(parsed[5]) || parsed[4] == "?" || parsed[2] == "?"`
            let year_without_seconds =
                ends_with_four_digits(&parsed[5]) || parsed[4] == "?" || parsed[2] == "?";
            if year_without_seconds {
                parsed.insert(0, String::new());
            } else {
                parsed.push(String::new());
            }
        }
        7 => {}
        _ => return Err(Invalid),
    }
    parsed.try_into().map_err(|_| Invalid)
}

/// `/\d{4}$/.test(s)`.
fn ends_with_four_digits(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 4 && b[b.len() - 4..].iter().all(u8::is_ascii_digit)
}

/// One list item of `extractParts`: `Number(item)` when that is not `NaN`,
/// else the text.
enum Item {
    Num(f64),
    Text(String),
}

/// `extractParts`' list handling: split on `,`, trim, drop empties, turn
/// numeric items into numbers, sort with `(a, b) => a - b`, join back.
fn sort_list(part: &str) -> String {
    let mut items: Vec<Item> = part
        .split(',')
        .map(js_trim)
        .filter(|s| !s.is_empty())
        .map(|s| match js_number(s) {
            Some(n) => Item::Num(n),
            None => Item::Text(s.to_string()),
        })
        .collect();
    if items.is_empty() {
        items.push(Item::Text("*".to_string()));
    }
    v8_sort(&mut items);
    items
        .iter()
        .map(|item| match item {
            Item::Num(n) => js_number_to_string(*n),
            Item::Text(t) => t.clone(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// cronstrue's comparator `(a, b) => a - b` through V8's `SortCompare`:
/// text is `NaN` as a number, and a `NaN` result counts as 0 (equal).
fn compare(a: &Item, b: &Item) -> f64 {
    match (a, b) {
        (Item::Num(x), Item::Num(y)) => {
            let d = x - y;
            if d.is_nan() { 0.0 } else { d }
        }
        _ => 0.0,
    }
}

/// V8's `Array.prototype.sort` (Torque TimSort, `third_party/v8/builtins/
/// array-sort.tq`) as it runs on fewer than 64 items, where the minimum run
/// is the whole array: `CountAndMakeRun` from 0, then `BinaryInsertionSort`
/// over the rest. The exact steps matter because text items compare equal to
/// everything, so the comparator is no total order.
///
/// From 64 items on V8 merges several runs; this keeps insertion-sorting,
/// which matches V8 for all-number and all-text lists (any stable sort does)
/// but may order a mixed list of 64+ items differently.
fn v8_sort(v: &mut [Item]) {
    let n = v.len();
    if n < 2 {
        return;
    }
    // CountAndMakeRun(0, n)
    let mut run = 2;
    let descending = compare(&v[1], &v[0]) < 0.0;
    for i in 2..n {
        let order = compare(&v[i], &v[i - 1]);
        if descending {
            if order >= 0.0 {
                break;
            }
        } else if order < 0.0 {
            break;
        }
        run += 1;
    }
    if descending {
        v[..run].reverse();
    }
    // BinaryInsertionSort(0, run, n)
    for start in run..n {
        let (mut left, mut right) = (0, start);
        while left < right {
            let mid = left + ((right - left) >> 1);
            if compare(&v[start], &v[mid]) < 0.0 {
                right = mid;
            } else {
                left = mid + 1;
            }
        }
        v[left..=start].rotate_right(1);
    }
}

/// `CronParser.prototype.normalize` (with `dayOfWeekStartIndexZero` and
/// `monthStartIndexZero: false`, so the month-digit pass is a no-op).
fn normalize(p: &mut [String; 7]) -> Parse<()> {
    p[3] = p[3].replacen('?', "*", 1);
    p[5] = p[5].replacen('?', "*", 1);
    p[2] = p[2].replacen('?', "*", 1);
    for i in [0, 1, 2] {
        if p[i].starts_with("0/") {
            p[i] = p[i].replacen("0/", "*/", 1);
        }
    }
    for i in [3, 4, 6] {
        if p[i].starts_with("1/") {
            p[i] = p[i].replacen("1/", "*/", 1);
        }
    }
    p[5] = sunday_seven_to_zero(&p[5]);
    if p[5] == "L" {
        p[5] = "6".to_string();
    }
    if p[3] == "?" {
        p[3] = "*".to_string();
    }
    if p[3].contains('W') && (p[3].contains(',') || p[3].contains('-')) {
        // "The 'W' character can be specified only when the day-of-month is
        // a single day, not a range or list of days."
        return Err(Invalid);
    }
    for (name, n) in DAY_NUMBERS {
        p[5] = replace_ascii_ci(&p[5], name, n);
    }
    for (name, n) in MONTH_NUMBERS {
        p[4] = replace_ascii_ci(&p[4], name, n);
    }
    if p[0] == "0" {
        p[0] = String::new();
    }
    // `!/\*|\-|\,|\//.test(p[2]) && (/\*|\//.test(p[1]) || /\*|\//.test(p[0]))`
    if !p[2].contains(['*', '-', ',', '/'])
        && (p[1].contains(['*', '/']) || p[0].contains(['*', '/']))
    {
        p[2] = format!("{0}-{0}", p[2]);
    }
    for (i, part) in p.iter_mut().enumerate() {
        if part.contains(',') {
            let joined = part
                .split(',')
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(",");
            *part = if joined.is_empty() {
                "*".to_string()
            } else {
                joined
            };
        }
        if part == "*/1" {
            *part = "*".to_string();
        }
        // `/^\*|\-|\,/`: starts with `*`, or holds `-` or `,`.
        if part.contains('/') && !(part.starts_with('*') || part.contains(['-', ','])) {
            let through = match i {
                4 => Some("12"),
                5 => Some("6"),
                6 => Some("9999"),
                _ => None,
            };
            if let Some(through) = through {
                let mut halves = part.split('/');
                let start = halves.next().unwrap_or_default();
                let step = halves.next().unwrap_or_default();
                *part = format!("{start}-{through}/{step}");
            }
        }
    }
    Ok(())
}

/// `normalize`'s day-of-week digit pass with `dayOfWeekStartIndexZero`:
/// `p.replace(/(^\d)|([^#/\s]\d)/g, ...)` turning a matched lone `7` into
/// `0`. A match is a digit at the start, or a digit after any character but
/// `#`, `/` or whitespace; matches do not overlap, so in `17` only the `1`
/// matches.
fn sunday_seven_to_zero(part: &str) -> String {
    let chars: Vec<char> = part.chars().collect();
    let mut out = String::with_capacity(part.len());
    let mut i = 0;
    while i < chars.len() {
        if i == 0 && chars[0].is_ascii_digit() {
            out.push(if chars[0] == '7' { '0' } else { chars[0] });
            i += 1;
        } else if i + 1 < chars.len()
            && !matches!(chars[i], '#' | '/')
            && !is_js_space(chars[i])
            && chars[i + 1].is_ascii_digit()
        {
            // `t.replace(/\D/, "")` is the digit alone only when the first
            // character is no digit; two digits never equal "7".
            out.push(chars[i]);
            let sunday = !chars[i].is_ascii_digit() && chars[i + 1] == '7';
            out.push(if sunday { '0' } else { chars[i + 1] });
            i += 2;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// `normalize`'s `days` table, in its (insertion) order.
const DAY_NUMBERS: [(&str, &str); 7] = [
    ("SUN", "0"),
    ("MON", "1"),
    ("TUE", "2"),
    ("WED", "3"),
    ("THU", "4"),
    ("FRI", "5"),
    ("SAT", "6"),
];

/// `normalize`'s `months` table, in its (insertion) order.
const MONTH_NUMBERS: [(&str, &str); 12] = [
    ("JAN", "1"),
    ("FEB", "2"),
    ("MAR", "3"),
    ("APR", "4"),
    ("MAY", "5"),
    ("JUN", "6"),
    ("JUL", "7"),
    ("AUG", "8"),
    ("SEP", "9"),
    ("OCT", "10"),
    ("NOV", "11"),
    ("DEC", "12"),
];

/// `s.replace(new RegExp(name, "gi"), n)` for an ASCII `name`: in a non-`u`
/// regex no non-ASCII character case-folds onto an ASCII letter, so ASCII
/// case-insensitive matching is exact.
fn replace_ascii_ci(s: &str, name: &str, n: &str) -> String {
    let (hay, needle) = (s.as_bytes(), name.as_bytes());
    let mut out = Vec::with_capacity(hay.len());
    let mut i = 0;
    while i < hay.len() {
        if hay.len() - i >= needle.len() && hay[i..i + needle.len()].eq_ignore_ascii_case(needle) {
            out.extend_from_slice(n.as_bytes());
            i += needle.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    // Only ASCII runs were swapped for ASCII, so this stays UTF-8.
    String::from_utf8(out).unwrap_or_default()
}

/// `CronParser.prototype.validate`: the allowed characters per part, then
/// `validateAnyRanges`.
fn validate(p: &[String; 7]) -> Parse<()> {
    for (i, part) in p.iter().enumerate() {
        let extra = match i {
            3 => "LW",
            5 => "L#",
            _ => "",
        };
        if !only_expected_characters(part, extra) {
            return Err(Invalid);
        }
    }
    // `validateAnyRanges` (no check on the year).
    let ranges = [
        (0.0, 59.0),
        (0.0, 59.0),
        (0.0, 23.0),
        (1.0, 31.0),
        (1.0, 12.0),
        (0.0, 6.0),
    ];
    for (part, (lo, hi)) in p.iter().zip(ranges) {
        if !in_range(part, lo, hi) {
            return Err(Invalid);
        }
    }
    Ok(())
}

/// `validateOnlyExpectedCharactersFound`: `[^0-9,\-*/<extra>]+` with the `gi`
/// flags never matches, so lower-case `l` and `w` pass where `L` and `W` do.
fn only_expected_characters(part: &str, extra: &str) -> bool {
    part.chars().all(|c| {
        c.is_ascii_digit()
            || matches!(c, ',' | '-' | '*' | '/')
            || extra.contains(c.to_ascii_uppercase())
    })
}

/// `RangeValidator.secondRange` and siblings: every `,` item whose
/// `parseInt(item, 10)` is a number must lie in `lo..=hi`.
fn in_range(part: &str, lo: f64, hi: f64) -> bool {
    part.split(',').all(|item| {
        let v = parse_int(item, true);
        v.is_nan() || (v >= lo && v <= hi)
    })
}

// ---------------------------------------------------------------------------
// ExpressionDescriptor
// ---------------------------------------------------------------------------

const DAYS_OF_THE_WEEK: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

const MONTHS_OF_THE_YEAR: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// `array[index]` for a JS number index: `undefined` off the array.
fn js_index(names: &[&str], index: f64) -> String {
    if index >= 0.0 && index < names.len() as f64 && index.fract() == 0.0 {
        names[index as usize].to_string()
    } else {
        "undefined".to_string()
    }
}

/// `ExpressionDescriptor` over the parsed parts.
struct Descriptor {
    p: [String; 7],
}

impl Descriptor {
    /// `getTimeOfDayDescription`.
    fn time_of_day(&self) -> String {
        let (seconds, minute, hour) = (&self.p[0], &self.p[1], &self.p[2]);
        // `StringUtilities.containsAny(x, ExpressionDescriptor.specialCharacters)`
        let special = |s: &str| s.contains(['/', '-', ',', '*']);
        if !special(minute) && !special(hour) && !special(seconds) {
            return format!("At {}", format_time(hour, minute, seconds));
        }
        if seconds.is_empty()
            && minute.contains('-')
            && !minute.contains(',')
            && !minute.contains('/')
            && !special(hour)
        {
            let mut bounds = minute.split('-');
            let from = bounds.next().unwrap_or_default();
            let to = bounds.next().unwrap_or_default();
            return format_template(
                "Every minute between %s and %s",
                &[&format_time(hour, from, ""), &format_time(hour, to, "")],
            );
        }
        if seconds.is_empty()
            && hour.contains(',')
            && !hour.contains('-')
            && !hour.contains('/')
            && !special(minute)
        {
            let hours: Vec<&str> = hour.split(',').collect();
            let mut description = "At".to_string();
            for (i, h) in hours.iter().enumerate() {
                description.push(' ');
                description += &format_time(h, minute, "");
                if i + 2 < hours.len() {
                    description.push(',');
                }
                if i + 2 == hours.len() {
                    description += " and";
                }
            }
            return description;
        }
        let seconds_description = segment(seconds, &mut Seconds, false);
        let minutes_description = segment(minute, &mut Minutes { seconds, hour }, false);
        let hours_description = segment(hour, &mut Hours::new(hour, minute), false);
        let mut description = seconds_description;
        if !description.is_empty() && !minutes_description.is_empty() {
            description += ", ";
        }
        description += &minutes_description;
        if minutes_description == hours_description {
            return description;
        }
        if !description.is_empty() && !hours_description.is_empty() {
            description += ", ";
        }
        description += &hours_description;
        description
    }

    /// `getDayOfMonthDescription`.
    fn day_of_month(&self) -> String {
        let expression = self.p[3].as_str();
        match expression {
            "L" => ", on the last day of the month".to_string(),
            "WL" | "LW" => ", on the last weekday of the month".to_string(),
            _ => {
                if let Some(found) = find_weekday_number(expression) {
                    let day = parse_int(&found.replacen('W', "", 1), false);
                    let day = if day == 1.0 {
                        "first weekday".to_string()
                    } else {
                        format_template("weekday nearest day %s", &[&js_number_to_string(day)])
                    };
                    return format_template(", on the %s of the month", &[&day]);
                }
                if let Some(offset) = find_last_day_offset(expression) {
                    return format_template(
                        ", %s days before the last day of the month",
                        &[offset],
                    );
                }
                if expression == "*" && self.p[5] != "*" {
                    return String::new();
                }
                segment(expression, &mut DayOfMonth, false)
            }
        }
    }

    /// `getDayOfWeekDescription`.
    fn day_of_week(&self) -> String {
        if self.p[5] == "*" {
            return String::new();
        }
        segment(
            &self.p[5],
            &mut DayOfWeek {
                day_of_month: &self.p[3],
            },
            false,
        )
    }

    /// `getMonthDescription`.
    fn month(&self) -> String {
        segment(&self.p[4], &mut Month, false)
    }

    /// `getYearDescription`.
    fn year(&self) -> String {
        segment(&self.p[6], &mut Year, false)
    }
}

/// The first match of `/(\d{1,2}W)|(W\d{1,2})/` (`getDayOfMonthDescription`).
fn find_weekday_number(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let at = |i: usize, c: u8| b.get(i) == Some(&c);
    for p in 0..b.len() {
        if digit(p) {
            if digit(p + 1) && at(p + 2, b'W') {
                return Some(&s[p..p + 3]);
            }
            if at(p + 1, b'W') {
                return Some(&s[p..p + 2]);
            }
        }
        if at(p, b'W') && digit(p + 1) {
            return Some(&s[p..if digit(p + 2) { p + 3 } else { p + 2 }]);
        }
    }
    None
}

/// The capture of the first match of `/L-(\d{1,2})/`
/// (`getDayOfMonthDescription`).
fn find_last_day_offset(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    (0..b.len())
        .find(|&p| b[p] == b'L' && b.get(p + 1) == Some(&b'-') && digit(p + 2))
        .map(|p| &s[p + 2..if digit(p + 3) { p + 4 } else { p + 3 }])
}

/// The callbacks `getSegmentDescription` takes from each `get*Description`.
trait Field {
    /// `allDescription`.
    fn all(&self) -> &'static str;
    /// `getSingleItemDescription`.
    fn single(&mut self, s: &str) -> String;
    /// `getIncrementDescriptionFormat`.
    fn increment(&mut self, s: &str) -> String;
    /// `getRangeDescriptionFormat`.
    fn range(&mut self, s: &str) -> String;
    /// `getDescriptionFormat`.
    fn format(&mut self, s: &str) -> String;
}

/// `ExpressionDescriptor.prototype.getSegmentDescription`. `plain_range`
/// stands for the list branch passing `i18n.commaX0ThroughX1` in place of
/// the field's range format.
fn segment(expression: &str, f: &mut dyn Field, plain_range: bool) -> String {
    let increment = expression.contains('/');
    let range = expression.contains('-');
    let multiple = expression.contains(',');
    if expression.is_empty() {
        return String::new();
    }
    if expression == "*" {
        return f.all().to_string();
    }
    if !increment && !range && !multiple {
        let template = f.format(expression);
        let item = f.single(expression);
        return format_template(&template, &[&item]);
    }
    if multiple {
        let segments: Vec<&str> = expression.split(',').collect();
        let n = segments.len();
        let mut content = String::new();
        for (i, s) in segments.iter().enumerate() {
            if i > 0 && n > 2 {
                content.push(',');
                if i < n - 1 {
                    content.push(' ');
                }
            }
            if i > 0 && n > 1 && (i == n - 1 || n == 2) {
                // `i18n.spaceAnd() + " "`
                content += " and ";
            }
            if s.contains('/') || s.contains('-') {
                let range_only = s.contains('-') && !s.contains('/');
                let mut current = segment(s, f, range_only || plain_range);
                if range_only {
                    current = current.replacen(", ", "", 1);
                }
                content += &current;
            } else if !increment {
                content += &f.single(s);
            } else {
                let current = segment(s, f, plain_range);
                content += current.strip_prefix(", ").unwrap_or(&current);
            }
        }
        if increment {
            return content;
        }
        let template = f.format(expression);
        return format_template(&template, &[&content]);
    }
    if increment {
        let mut halves = expression.split('/');
        let start = halves.next().unwrap_or_default();
        let step = halves.next().unwrap_or_default();
        let template = f.increment(step);
        let mut description = format_template(&template, &[step]);
        if start.contains('-') {
            let range_description = range_segment(start, f, plain_range);
            if !range_description.starts_with(", ") {
                description += ", ";
            }
            description += &range_description;
        } else if !start.contains('*') {
            let template = f.format(start);
            let item = f.single(start);
            let item = format_template(&template, &[&item]).replacen(", ", "", 1);
            // `i18n.commaStartingX0()`
            description += &format_template(", starting %s", &[&item]);
        }
        return description;
    }
    range_segment(expression, f, plain_range)
}

/// `ExpressionDescriptor.prototype.generateRangeSegmentDescription`.
fn range_segment(expression: &str, f: &mut dyn Field, plain_range: bool) -> String {
    let mut bounds = expression.split('-');
    let from = f.single(bounds.next().unwrap_or_default());
    let to = f.single(bounds.next().unwrap_or_default());
    let template = if plain_range {
        ", %s through %s".to_string()
    } else {
        f.range(expression)
    };
    format_template(&template, &[&from, &to])
}

/// `getSecondsDescription`'s callbacks.
struct Seconds;

impl Field for Seconds {
    fn all(&self) -> &'static str {
        "every second"
    }
    fn single(&mut self, s: &str) -> String {
        s.to_string()
    }
    fn increment(&mut self, s: &str) -> String {
        format_template("every %s seconds", &[s])
    }
    fn range(&mut self, _: &str) -> String {
        "seconds %s through %s past the minute".to_string()
    }
    fn format(&mut self, s: &str) -> String {
        // `parseInt(s) < 20` picks between two English strings that agree.
        if s == "0" {
            ""
        } else {
            "at %s seconds past the minute"
        }
        .to_string()
    }
}

/// `getMinutesDescription`'s callbacks.
struct Minutes<'a> {
    seconds: &'a str,
    hour: &'a str,
}

impl Field for Minutes<'_> {
    fn all(&self) -> &'static str {
        "every minute"
    }
    fn single(&mut self, s: &str) -> String {
        s.to_string()
    }
    fn increment(&mut self, s: &str) -> String {
        format_template("every %s minutes", &[s])
    }
    fn range(&mut self, _: &str) -> String {
        "minutes %s through %s past the hour".to_string()
    }
    fn format(&mut self, s: &str) -> String {
        if s == "0" && !self.hour.contains('/') && self.seconds.is_empty() {
            "every hour"
        } else if s == "0" {
            // `i18n.onTheHour()`
            "on the hour"
        } else {
            "at %s minutes past the hour"
        }
        .to_string()
    }
}

/// `getHoursDescription`'s callbacks: a range's end hour reads `:59` unless
/// the minute part is `0`, found by counting `getSingleItemDescription` calls.
struct Hours<'a> {
    minute: &'a str,
    /// `rangeEndValues`: (value, call index).
    range_ends: Vec<(String, usize)>,
    /// `evaluationIndex`.
    calls: usize,
}

impl<'a> Hours<'a> {
    fn new(expression: &str, minute: &'a str) -> Self {
        let mut range_ends = Vec::new();
        let mut index = 0;
        let head = expression.split('/').next().unwrap_or_default();
        for range in head.split(',') {
            let parts: Vec<&str> = range.split('-').collect();
            if parts.len() == 2 {
                range_ends.push((parts[1].to_string(), index + 1));
            }
            index += parts.len();
        }
        Hours {
            minute,
            range_ends,
            calls: 0,
        }
    }
}

impl Field for Hours<'_> {
    fn all(&self) -> &'static str {
        "every hour"
    }
    fn single(&mut self, s: &str) -> String {
        let range_end = self
            .range_ends
            .iter()
            .any(|(v, i)| v == s && *i == self.calls);
        self.calls += 1;
        format_time(
            s,
            if range_end && self.minute != "0" {
                "59"
            } else {
                "0"
            },
            "",
        )
    }
    fn increment(&mut self, s: &str) -> String {
        format_template("every %s hours", &[s])
    }
    fn range(&mut self, _: &str) -> String {
        "between %s and %s".to_string()
    }
    fn format(&mut self, _: &str) -> String {
        "at %s".to_string()
    }
}

/// `getDayOfMonthDescription`'s callbacks.
struct DayOfMonth;

impl Field for DayOfMonth {
    fn all(&self) -> &'static str {
        ", every day"
    }
    fn single(&mut self, s: &str) -> String {
        if s == "L" { "the last day" } else { s }.to_string()
    }
    fn increment(&mut self, s: &str) -> String {
        if s == "1" {
            ", every day"
        } else {
            ", every %s days in a month"
        }
        .to_string()
    }
    fn range(&mut self, _: &str) -> String {
        ", between day %s and %s of the month".to_string()
    }
    fn format(&mut self, _: &str) -> String {
        ", on day %s of the month".to_string()
    }
}

/// `getDayOfWeekDescription`'s callbacks.
struct DayOfWeek<'a> {
    day_of_month: &'a str,
}

impl Field for DayOfWeek<'_> {
    fn all(&self) -> &'static str {
        ", every day"
    }
    fn single(&mut self, s: &str) -> String {
        let hash = s.find('#');
        let day = match hash {
            Some(i) => s[..i].to_string(),
            None if s.contains('L') => s.replacen('L', "", 1),
            None => s.to_string(),
        };
        let name = js_index(&DAYS_OF_THE_WEEK, parse_int(&day, false));
        match hash {
            Some(i) => {
                let nth = match &s[i + 1..] {
                    "1" => "first",
                    "2" => "second",
                    "3" => "third",
                    "4" => "fourth",
                    "5" => "fifth",
                    _ => "null",
                };
                format!("{nth} {name}")
            }
            None => name,
        }
    }
    fn increment(&mut self, s: &str) -> String {
        if parse_int(s, false) == 1.0 {
            String::new()
        } else {
            format_template(", every %s days of the week", &[s])
        }
    }
    fn range(&mut self, _: &str) -> String {
        // `commaAndX0ThroughX1` and `commaX0ThroughX1` read the same.
        ", %s through %s".to_string()
    }
    fn format(&mut self, s: &str) -> String {
        if s.contains('#') {
            // `i18n.commaOnThe().trim() + i18n.spaceX0OfTheMonth()`
            ", on the %s of the month"
        } else if s.contains('L') {
            ", on the last %s of the month"
        } else if self.day_of_month != "*" {
            ", and on %s"
        } else {
            ", only on %s"
        }
        .to_string()
    }
}

/// `getMonthDescription`'s callbacks.
struct Month;

impl Field for Month {
    fn all(&self) -> &'static str {
        ""
    }
    fn single(&mut self, s: &str) -> String {
        js_index(&MONTHS_OF_THE_YEAR, parse_int(s, false) - 1.0)
    }
    fn increment(&mut self, s: &str) -> String {
        if parse_int(s, false) == 1.0 {
            String::new()
        } else {
            format_template(", every %s months", &[s])
        }
    }
    fn range(&mut self, _: &str) -> String {
        ", %s through %s".to_string()
    }
    fn format(&mut self, _: &str) -> String {
        ", only in %s".to_string()
    }
}

/// `getYearDescription`'s callbacks.
struct Year;

impl Field for Year {
    fn all(&self) -> &'static str {
        ""
    }
    fn single(&mut self, s: &str) -> String {
        // `/^\d+$/.test(s) ? new Date(parseInt(s), 1).getFullYear().toString() : s`
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return s.to_string();
        }
        let mut year = parse_int(s, false);
        if (0.0..=99.0).contains(&year) {
            year += 1900.0;
        }
        // Past 275760-09-13 a `Date` is invalid, and its year `NaN`.
        if year > 275_760.0 {
            year = f64::NAN;
        }
        js_number_to_string(year)
    }
    fn increment(&mut self, s: &str) -> String {
        format_template(", every %s years", &[s])
    }
    fn range(&mut self, _: &str) -> String {
        ", %s through %s".to_string()
    }
    fn format(&mut self, _: &str) -> String {
        ", only in %s".to_string()
    }
}

/// `ExpressionDescriptor.prototype.formatTime` in 12-hour form. `NaN` from
/// a non-numeric part flows through as in JS (`"00NaN".substring(3)`).
fn format_time(hour_expression: &str, minute_expression: &str, second_expression: &str) -> String {
    let mut hour = parse_int(hour_expression, false);
    let mut minute = parse_int(minute_expression, false);
    if minute >= 60.0 {
        minute -= 60.0;
        hour += 1.0;
    } else if minute < 0.0 {
        minute += 60.0;
        hour -= 1.0;
    }
    if hour >= 24.0 {
        hour -= 24.0;
    } else if hour < 0.0 {
        hour += 24.0;
    }
    // `getPeriod(hour)`
    let period = if hour >= 12.0 { " PM" } else { " AM" };
    if hour > 12.0 {
        hour -= 12.0;
    }
    if hour == 0.0 {
        hour = 12.0;
    }
    let second = if second_expression.is_empty() {
        String::new()
    } else {
        format!(":{}", last_two(second_expression))
    };
    let hour = last_two(&js_number_to_string(hour));
    let minute = last_two(&js_number_to_string(minute));
    format!("{hour}:{minute}{second}{period}")
}

/// `("00" + s).substring(s.length)`: the last two characters of `"00" + s`.
fn last_two(s: &str) -> String {
    let padded: Vec<char> = format!("00{s}").chars().collect();
    padded[padded.len() - 2..].iter().collect()
}

/// `StringUtilities.format`: each `%s` takes the next value, `undefined` once
/// they run out.
fn format_template(template: &str, values: &[&str]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut values = values.iter();
    let mut rest = template;
    while let Some(at) = rest.find("%s") {
        out += &rest[..at];
        out += values.next().copied().unwrap_or("undefined");
        rest = &rest[at + 2..];
    }
    out += rest;
    out
}

// ---------------------------------------------------------------------------
// JS primitives
// ---------------------------------------------------------------------------

/// ECMAScript `WhiteSpace` and `LineTerminator` (what `trim` and `\s` take).
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `String.prototype.trim`.
fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `parseInt(s)` (`radix_10`: `parseInt(s, 10)`, no `0x` prefix): the
/// leading integer after whitespace and a sign, `NaN` when there is none.
fn parse_int(s: &str, radix_10: bool) -> f64 {
    let t = s.trim_start_matches(is_js_space);
    let (negative, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let (radix, t) = match t.get(..2) {
        Some("0x" | "0X") if !radix_10 => (16, &t[2..]),
        _ => (10, t),
    };
    let end = t.find(|c: char| !c.is_digit(radix)).unwrap_or(t.len());
    let digits = &t[..end];
    if digits.is_empty() {
        return f64::NAN;
    }
    let value = if radix == 10 {
        digits.parse().unwrap_or(f64::NAN)
    } else {
        radix_value(digits, radix)
    };
    if negative { -value } else { value }
}

/// The value of non-empty, valid `radix` digits.
fn radix_value(digits: &str, radix: u32) -> f64 {
    digits
        .chars()
        .filter_map(|c| c.to_digit(radix))
        .fold(0.0, |v, d| v * f64::from(radix) + f64::from(d))
}

/// `Number(s)` on a string (`StringToNumber`); `None` is `NaN`.
fn js_number(s: &str) -> Option<f64> {
    let t = js_trim(s);
    if t.is_empty() {
        return Some(0.0);
    }
    let radix = match t.get(..2) {
        Some("0x" | "0X") => 16,
        Some("0o" | "0O") => 8,
        Some("0b" | "0B") => 2,
        _ => 0,
    };
    if radix != 0 {
        let digits = &t[2..];
        return (!digits.is_empty() && digits.chars().all(|c| c.is_digit(radix)))
            .then(|| radix_value(digits, radix));
    }
    let unsigned = t.strip_prefix(['+', '-']).unwrap_or(t);
    if unsigned == "Infinity" {
        return Some(if t.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    if !is_decimal_literal(unsigned) {
        return None;
    }
    t.parse().ok()
}

/// `StrUnsignedDecimalLiteral` without `Infinity`: digits with an optional
/// fraction (one side may be empty, not both) and exponent.
fn is_decimal_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let digits_from = |mut i: usize| {
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        i
    };
    let mut i = digits_from(0);
    let mut mantissa_digits = i;
    if b.get(i) == Some(&b'.') {
        let end = digits_from(i + 1);
        mantissa_digits += end - (i + 1);
        i = end;
    }
    if mantissa_digits == 0 {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let end = digits_from(i);
        if end == i {
            return false;
        }
        i = end;
    }
    i == b.len()
}

/// `Number.prototype.toString()`: shortest round-trip digits, positional
/// from 1e-6 up to 1e21, exponent form (`1e+21`) outside.
fn js_number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if x == 0.0 {
        return "0".to_string();
    }
    if (1e-6..1e21).contains(&x.abs()) {
        return format!("{x}");
    }
    let s = format!("{x:e}");
    match s.split_once('e') {
        Some((mantissa, exponent)) if !exponent.starts_with('-') => {
            format!("{mantissa}e+{exponent}")
        }
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `tests/unit/cc-parity-2.1.334-cron-step-describe.test.ts`.

    #[test]
    fn a_90_minute_step_reads_as_hourly_matching_when_it_fires() {
        assert_eq!(describe_cron("*/90 * * * *"), "Every hour");
        // `nextFires("*/90 * * * *", 3, new Date(2026, 0, 1, 0, 30))`, in UTC.
        let from = 1_767_227_400_000.0; // 2026-01-01T00:30:00Z
        let hour = 3_600_000;
        let fires = cron::next_fires_in("*/90 * * * *", 3, from, cron::Zone::Fixed(0));
        let start = 1_767_225_600_000; // 2026-01-01T00:00:00Z
        assert_eq!(fires, [start + hour, start + 2 * hour, start + 3 * hour]);
    }

    #[test]
    fn a_60_minute_and_a_24_hour_step_are_not_described_as_written() {
        assert!(!describe_cron("*/60 * * * *").contains("60 minutes"));
        assert!(!describe_cron("0 */24 * * *").contains("24 hours"));
    }

    #[test]
    fn a_30_hour_step_reads_as_once_a_day_at_midnight() {
        assert_eq!(describe_cron("0 */30 * * *"), "At 12:00 AM");
    }

    #[test]
    fn an_over_range_step_keeps_the_other_fields() {
        assert_eq!(
            describe_cron("*/90 9-17 * * *"),
            "Every hour, between 09:00 AM and 05:00 PM"
        );
    }

    #[test]
    fn in_range_steps_keep_their_usual_wording() {
        assert_eq!(describe_cron("*/15 * * * *"), "Every 15 minutes");
        assert_eq!(describe_cron("*/45 * * * *"), "Every 45 minutes");
        assert_eq!(describe_cron("0 */2 * * *"), "On the hour, every 2 hours");
        assert_eq!(
            describe_cron("0 9 * * 1-5"),
            "At 09:00 AM, Monday through Friday"
        );
    }

    #[test]
    fn invalid_expressions_are_still_reported_as_invalid() {
        assert_eq!(describe_cron("*/90 nope * * *"), INVALID_EXPRESSION);
    }

    #[test]
    fn the_over_range_check_reads_the_minute_and_hour_fields() {
        assert!(has_over_range_step("*/90 * * * *"));
        assert!(has_over_range_step("0 */24 * * *"));
        assert!(has_over_range_step("5/060 * * * *"));
        assert!(has_over_range_step("1,*/90 * * * *"));
        // Six fields: a leading seconds field.
        assert!(has_over_range_step("*/90 0 */24 * * *"));
        assert!(!has_over_range_step("*/90 0 9 * * *"));
        assert!(!has_over_range_step("*/59 */23 * * *"));
        assert!(!has_over_range_step("* * */90 * *"));
        // A step only counts at a part's end.
        assert!(!has_over_range_step("*/90x * * * *"));
        assert!(!has_over_range_step("*/90/1 * * * *"));
        assert!(!has_over_range_step(""));
    }
}
