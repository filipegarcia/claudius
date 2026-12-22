//! The new-session splash (T07b2d): `components/chat/SplashScreen.tsx`'s
//! view mode as data, no GPUI. What the view draws over an empty
//! transcript: the Claudius mark, a greeting, and the workspace's
//! suggestion chips, each of which sends itself as a prompt
//! (`onPickExample`, `ChatSurface`'s `handleSend`).
//!
//! - [`SplashData`]: `useSplashExamples`'s state (`lib/client/useSplashExamples.ts`):
//!   the built-in chips until `GET /api/splash-examples` answers, then the
//!   workspace's chips and the greeting's name; a failed or garbled answer
//!   keeps what it had, as the hook's `catch` does.
//! - [`greeting_for`]: `lib/client/greeting.ts`, the time-of-day greeting,
//!   rotated by a 10-minute bucket of the clock ([`greeting_at`]).
//! - The layout numbers (`SplashScreen.tsx:126-186`), and [`columns`], the
//!   grid's `sm:grid-cols-2`.
//!
//! Not here yet: the edit mode (the pencil's "Edit dashboard", the name
//! field, the chip editor and `PUT` / `DELETE /api/splash-examples`).

use chrono::{Local, TimeZone as _, Timelike as _};
use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
use claudius_core::customization_auto_fix::replace_all;
use claudius_core::js_string;
use serde_json::Value;

/// The hook's endpoint.
pub const SPLASH_EXAMPLES_URL: &str = "/api/splash-examples";

/// `FALLBACK_DEFAULTS` (useSplashExamples.ts:14-19), the server's
/// `DEFAULT_SPLASH_EXAMPLES` mirrored for the first paint.
pub const FALLBACK_EXAMPLES: [&str; 4] = claudius_core::splash_examples::DEFAULT_SPLASH_EXAMPLES;

/// A chip's `title` (SplashScreen.tsx:177).
pub const CHIP_TITLE: &str = "Send as prompt";

/// The mark's `title` (`ClaudiusMark`'s default): its `aria-label`.
pub const MARK_LABEL: &str = "Claudius";

/// `<ClaudiusMark size={96}>`: 96 wide, `size * 1.25` tall.
pub const MARK_W: f32 = 96.;
pub const MARK_H: f32 = 120.;
/// The mark's `mb-4`.
pub const MARK_MB: f32 = 16.;
/// The mark's `opacity-80`.
pub const MARK_OPACITY: f32 = 0.8;

/// The greeting's `text-3xl` (1.875rem / 2.25rem).
pub const GREETING_SIZE: f32 = 30.;
pub const GREETING_LEADING: f32 = 36.;
/// The greeting's `mb-6`.
pub const GREETING_MB: f32 = 24.;

/// The grid's `max-w-5xl`.
pub const GRID_MAX_W: f32 = 1024.;
/// The grid's `gap-3`, between rows and columns.
pub const GRID_GAP: f32 = 12.;
/// Tailwind's `sm` breakpoint: from a 640 px viewport the grid has two
/// columns.
pub const SM_MIN_W: f32 = 640.;

/// A chip's `px-4 py-3`, `rounded-lg`, and its `text-sm` line.
pub const CHIP_PX: f32 = 16.;
pub const CHIP_PY: f32 = 12.;
pub const CHIP_RADIUS: f32 = 8.;
pub const CHIP_TEXT: f32 = 14.;
pub const CHIP_LEADING: f32 = 20.;

/// The grid's columns in a `viewport_w` wide window: `grid-cols-1
/// sm:grid-cols-2`.
pub fn columns(viewport_w: f32) -> usize {
    if viewport_w >= SM_MIN_W { 2 } else { 1 }
}

/// `useSplashExamples`' state as the splash reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct SplashData {
    /// The chips, in order.
    pub examples: Vec<String>,
    /// The user's typed name (`displayName.override`).
    pub name_override: Option<String>,
    /// The account's name (`displayName.fallback`).
    pub name_fallback: Option<String>,
}

impl Default for SplashData {
    /// The first paint: the built-in chips, no name.
    fn default() -> Self {
        SplashData {
            examples: FALLBACK_EXAMPLES.iter().map(|s| (*s).to_owned()).collect(),
            name_override: None,
            name_fallback: None,
        }
    }
}

impl SplashData {
    /// `displayNameOverride ?? displayNameFallback ?? null`.
    pub fn display_name(&self) -> Option<&str> {
        self.name_override
            .as_deref()
            .or(self.name_fallback.as_deref())
    }

    /// The fetch's `.then` (useSplashExamples.ts:76-98): `!res.ok` and a
    /// body that isn't JSON reject into the `catch`, which keeps the state;
    /// a `null` body throws at `d.examples`, the same. Otherwise the chips
    /// are `d.examples` when it is an array, else the built-in ones, and
    /// each name is its field or none.
    ///
    /// Strings are shown as a browser shows them, a lone surrogate as
    /// U+FFFD. A non-string chip (the route sends none) shows as React
    /// renders it: a number as its JS text, anything else empty. A
    /// non-string name (the route sends none) reads as none.
    pub fn read(&mut self, outcome: &FetchOutcome) {
        let FetchOutcome::Response { status, body } = outcome else {
            return;
        };
        if !(200..300).contains(status) {
            return;
        }
        let text = body.strip_prefix('\u{feff}').unwrap_or(body);
        let Ok(d) = js_string::parse(text) else {
            return;
        };
        if d.is_null() {
            return;
        }
        self.examples = match d.get("examples") {
            Some(Value::Array(items)) => items.iter().map(chip_text).collect(),
            _ => SplashData::default().examples,
        };
        let name = |key: &str| {
            d.get("displayName")
                .and_then(|n| n.get(key))
                .and_then(Value::as_str)
                .map(|s| js_string::lossy(s).into_owned())
        };
        self.name_override = name("override");
        self.name_fallback = name("fallback");
    }
}

/// What `{s}` renders for one entry of `d.examples`.
fn chip_text(v: &Value) -> String {
    match v {
        Value::String(s) => js_string::lossy(s).into_owned(),
        Value::Number(n) => n
            .as_f64()
            .map(claudius_agent::js::number_to_string)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// The hook's `GET` (`fetch("/api/splash-examples", { signal })`).
pub fn examples_request() -> FetchRequest {
    FetchRequest {
        id: FetchId(0),
        method: "GET",
        url: SPLASH_EXAMPLES_URL.into(),
        headers: Vec::new(),
        body: None,
    }
}

// ---- greeting.ts ----------------------------------------------------------

/// `Band`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    Morning,
    Afternoon,
    Evening,
    Night,
}

const NAME_TOKEN: &str = "{name}";

/// `BAND_PHRASES`.
fn band_phrases(band: Band) -> &'static [&'static str] {
    match band {
        Band::Morning => &[
            "Good morning",
            "Morning",
            "Rise and shine",
            "Top of the morning",
            "Coffee's ready",
            "Good morning, {name}",
            "Up bright and early, {name}?",
        ],
        Band::Afternoon => &[
            "Good afternoon",
            "Afternoon",
            "Good afternoon, {name}",
            "Afternoon, {name}",
            "Hope your day's going well, {name}",
        ],
        Band::Evening => &[
            "Good evening",
            "Evening",
            "Good evening, {name}",
            "Evening, {name}",
            "Winding down or just getting started, {name}?",
        ],
        Band::Night => &[
            "Working late",
            "Still up",
            "Burning the midnight oil",
            "Working late, {name}?",
            "Still up, {name}?",
            "The night is young, {name}",
        ],
    }
}

/// `ANYTIME_PHRASES`: 13 plain lines, then 20 with the name.
const ANYTIME_PHRASES: &[&str] = &[
    "Hello",
    "Hey there",
    "Hi!",
    "Welcome back",
    "Howdy",
    "Greetings",
    "What are we building today?",
    "Ready to ship?",
    "Let's go",
    "Let's build something",
    "What's cooking?",
    "Back at it",
    "At your service",
    "Hello, {name}",
    "Hey, {name}",
    "Welcome back, {name}",
    "Howdy, {name}",
    "Greetings, {name}",
    "The return of {name}",
    "Look who's back \u{2014} {name}",
    "It's {name}!",
    "{name} is in the building",
    "Ah, {name}. We meet again",
    "{name} returns",
    "Long time no see, {name}",
    "Reporting for duty, {name}?",
    "Ready to ship, {name}?",
    "What's cooking, {name}?",
    "{name}, at your service",
    "Salutations, {name}",
    "Welcome to the lair, {name}",
    "Greetings, traveler {name}",
    "Behold, {name}",
];

/// `timeBand(hour)`.
pub fn time_band(hour: u32) -> Band {
    match hour {
        5..=11 => Band::Morning,
        12..=16 => Band::Afternoon,
        17..=21 => Band::Evening,
        _ => Band::Night,
    }
}

/// `pickGreeting({ hour, seed, name })`: one of the band's and the anytime
/// phrases, `|seed| % n`; without a name (`null` or `""`) the templated
/// ones are left out, with one, `{name}` is replaced (`replaceAll`, `$`
/// patterns and all).
pub fn pick_greeting(hour: u32, seed: i64, name: Option<&str>) -> String {
    let name = name.filter(|n| !n.is_empty());
    let pool = band_phrases(time_band(hour))
        .iter()
        .chain(ANYTIME_PHRASES)
        .copied()
        .filter(|p| name.is_some() || !p.contains(NAME_TOKEN))
        .collect::<Vec<_>>();
    let choice = pool[(seed.unsigned_abs() % pool.len() as u64) as usize];
    match name {
        Some(n) => replace_all(choice, NAME_TOKEN, n),
        None => choice.to_owned(),
    }
}

/// `greetingFor(name, { hour, seed })`: the phrase, with `, <name>` after
/// it unless it already says the name.
pub fn greeting_for(name: Option<&str>, hour: u32, seed: i64) -> String {
    let phrase = pick_greeting(hour, seed, name);
    match name.filter(|n| !n.is_empty()) {
        Some(n) if !phrase.contains(n) => format!("{phrase}, {n}"),
        _ => phrase,
    }
}

/// The splash's `ROTATION_MS`: a new greeting every 10 minutes.
pub const ROTATION_MS: f64 = 10. * 60. * 1000.;

/// The splash's `useMemo` (SplashScreen.tsx:68-74) at `now_ms`: the local
/// hour (`getHours()`) and the 10-minute bucket of the epoch as the seed.
pub fn greeting_at(name: Option<&str>, now_ms: f64) -> String {
    let hour = Local
        .timestamp_millis_opt(now_ms as i64)
        .single()
        .map_or(0, |t| t.hour());
    greeting_for(name, hour, (now_ms / ROTATION_MS).floor() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_split_the_day_as_the_ts() {
        let bands: Vec<Band> = (0..24).map(time_band).collect();
        assert_eq!(bands[4], Band::Night);
        assert_eq!(bands[5], Band::Morning);
        assert_eq!(bands[11], Band::Morning);
        assert_eq!(bands[12], Band::Afternoon);
        assert_eq!(bands[16], Band::Afternoon);
        assert_eq!(bands[17], Band::Evening);
        assert_eq!(bands[21], Band::Evening);
        assert_eq!(bands[22], Band::Night);
        assert_eq!(bands[0], Band::Night);
    }

    #[test]
    fn the_pool_is_the_band_then_anytime() {
        // Morning, no name: 5 plain morning lines, then 13 plain anytime.
        let plain: Vec<String> = (0..18).map(|s| pick_greeting(9, s, None)).collect();
        assert_eq!(plain[0], "Good morning");
        assert_eq!(plain[4], "Coffee's ready");
        assert_eq!(plain[5], "Hello");
        assert_eq!(plain[11], "What are we building today?");
        assert_eq!(plain[17], "At your service");
        // It wraps.
        assert_eq!(pick_greeting(9, 18, None), "Good morning");
        // `Math.abs(seed)`.
        assert_eq!(pick_greeting(9, -1, None), "Morning");
        // With a name, every line (7 + 33 = 40).
        assert_eq!(pick_greeting(9, 5, Some("Ada")), "Good morning, Ada");
        assert_eq!(pick_greeting(9, 39, Some("Ada")), "Behold, Ada");
        assert_eq!(pick_greeting(9, 40, Some("Ada")), "Good morning");
        assert_eq!(pick_greeting(9, 7, Some("")), pick_greeting(9, 7, None));
    }

    #[test]
    fn a_name_is_appended_unless_the_phrase_has_it() {
        assert_eq!(greeting_for(Some("Ada"), 9, 0), "Good morning, Ada");
        assert_eq!(greeting_for(Some("Ada"), 9, 6), "Up bright and early, Ada?");
        assert_eq!(greeting_for(None, 9, 0), "Good morning");
        assert_eq!(greeting_for(Some(""), 9, 0), "Good morning");
        // `replaceAll`'s `$&` puts the token back; the name is then added.
        assert_eq!(
            greeting_for(Some("$&"), 9, 6),
            "Up bright and early, {name}?, $&"
        );
    }

    #[test]
    fn the_fetch_replaces_or_keeps_the_state() {
        let ok = |body: &str| FetchOutcome::Response {
            status: 200,
            body: body.into(),
        };
        let mut d = SplashData::default();
        assert_eq!(d.examples, FALLBACK_EXAMPLES);
        d.read(&ok(
            r#"{"examples":["a","\ud83d b",3],"displayName":{"override":null,"fallback":"Ada"}}"#,
        ));
        assert_eq!(d.examples, ["a", "\u{FFFD} b", "3"]);
        assert_eq!(d.display_name(), Some("Ada"));
        // Rejections keep it.
        for o in [
            FetchOutcome::Failed("Failed to fetch".into()),
            FetchOutcome::Response {
                status: 500,
                body: "{}".into(),
            },
            ok("not json"),
            ok("null"),
        ] {
            let before = d.clone();
            d.read(&o);
            assert_eq!(d, before, "{o:?}");
        }
        // A body without the fields: the built-in chips, no name.
        d.read(&ok("7"));
        assert_eq!(d, SplashData::default());
        d.read(&ok(r#"{"displayName":{"override":"","fallback":"Ada"}}"#));
        assert_eq!(d.display_name(), Some(""));
    }
}
