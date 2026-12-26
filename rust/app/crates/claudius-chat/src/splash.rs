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
//! - The edit mode (T07b2d1, the pencil's "Edit dashboard"): [`SplashDraft`],
//!   `draft` / `nameDraft` and what Save sends ([`SplashSave`], `PUT
//!   /api/splash-examples`, [`save_request`]); "Reset to defaults"
//!   ([`reset_request`], `DELETE`); what each answer changes
//!   ([`SplashData::read_saved`], [`SplashData::read_reset`]); and the
//!   inputs' `maxLength` ([`html_max_length`], [`cap_insert`]).

use chrono::{Local, TimeZone as _, Timelike as _};
use claudius_agent::js;
use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
use claudius_core::customization_auto_fix::replace_all;
use claudius_core::js_string;
use claudius_core::splash_examples::{
    JsString, SPLASH_DISPLAY_NAME_MAX_LEN, SPLASH_EXAMPLE_MAX_LEN, SPLASH_EXAMPLES_MAX,
    clean_examples, json_array,
};
use serde_json::{Value, json};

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

// ---- the edit mode's layout (SplashScreen.tsx:136-275) ---------------------

/// The toolbar's `mt-3`, under the grid in both modes.
pub const TOOLBAR_MT: f32 = 12.;
/// The toolbar's `gap-2` and `text-[11px]` (its line, the page's
/// `line-height: 1.5`: 16.5 px).
pub const TOOLBAR_GAP: f32 = 8.;
pub const TOOLBAR_TEXT: f32 = 11.;
pub const TOOLBAR_LEADING: f32 = 16.5;
/// The pencil: `p-1.5`, `rounded-md`, a transparent border, a 14 px
/// `Pencil` (28 x 28).
pub const PENCIL_P: f32 = 6.;
pub const PENCIL_ICON: f32 = 14.;
/// Save / Cancel / Reset: `px-2 py-1`, `rounded-md`, `gap-1`, 12 px icons.
pub const TOOL_PX: f32 = 8.;
pub const TOOL_PY: f32 = 4.;
pub const TOOL_GAP: f32 = 4.;
pub const TOOL_ICON: f32 = 12.;
/// `rounded-md`.
pub const TOOL_RADIUS: f32 = 6.;
/// The count's `ml-1 opacity-60`.
pub const COUNT_ML: f32 = 4.;
pub const COUNT_OPACITY: f32 = 0.6;

/// The name row: `mb-3 max-w-md gap-2 px-3 py-2 rounded-lg text-sm`.
pub const NAME_MB: f32 = 12.;
pub const NAME_MAX_W: f32 = 448.;
pub const NAME_GAP: f32 = 8.;
pub const NAME_PX: f32 = 12.;
pub const NAME_PY: f32 = 8.;
/// The name input's `px-1 py-1` around its 20 px line (28 tall).
pub const NAME_INPUT_PX: f32 = 4.;
pub const NAME_INPUT_PY: f32 = 4.;

/// An edit row: `gap-1 px-3 py-1.5 rounded-lg`; its input `px-1 py-1.5
/// text-sm` (32 tall); its trash button `rounded p-1`, a 14 px `Trash2`.
pub const ROW_GAP: f32 = 4.;
pub const ROW_PX: f32 = 12.;
pub const ROW_PY: f32 = 6.;
pub const ROW_INPUT_PX: f32 = 4.;
pub const ROW_INPUT_PY: f32 = 6.;
pub const TRASH_P: f32 = 4.;
pub const TRASH_RADIUS: f32 = 4.;
pub const TRASH_ICON: f32 = 14.;
/// "Add suggestion": `gap-1.5 px-4 py-3`, a dashed border, a 14 px `Plus`.
pub const ADD_GAP: f32 = 6.;
pub const ADD_ICON: f32 = 14.;

/// The pencil's `aria-label` and `title`.
pub const EDIT_LABEL: &str = "Edit dashboard";
/// The name field's `<label>`.
pub const NAME_LABEL: &str = "Your name";
/// The name field's placeholder without a fallback name.
pub const NAME_PLACEHOLDER: &str = "First name";
/// The trash button's `title` (its name).
pub const REMOVE_LABEL: &str = "Remove suggestion";
pub const ADD_LABEL: &str = "Add suggestion";
pub const SAVE_LABEL: &str = "Save";
pub const SAVING_LABEL: &str = "Saving\u{2026}";
pub const CANCEL_LABEL: &str = "Cancel";
pub const RESET_LABEL: &str = "Reset to defaults";
/// The reset button's `title`.
pub const RESET_TITLE: &str = "Restore the built-in suggestions and clear your name override";

/// An edit row's placeholder (and so its name): `Suggestion ${index + 1}`.
pub fn suggestion_placeholder(index: usize) -> String {
    format!("Suggestion {}", index + 1)
}

/// The name field's placeholder: `displayNameFallback ?? "First name"`.
pub fn name_placeholder(data: &SplashData) -> String {
    data.name_fallback
        .clone()
        .unwrap_or_else(|| NAME_PLACEHOLDER.to_owned())
}

/// `limits` (useSplashExamples.ts:21): JS numbers, as the route sends them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// `maxLen`: an edit row's `maxLength`.
    pub max_len: f64,
    /// `maxCount`: the most rows ("Add suggestion" shows below it).
    pub max_count: f64,
    /// `nameMaxLen`: the name field's `maxLength`.
    pub name_max_len: f64,
}

impl Default for Limits {
    /// `FALLBACK_LIMITS`.
    fn default() -> Self {
        Limits {
            max_len: 240.,
            max_count: 12.,
            name_max_len: 60.,
        }
    }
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
    /// `customized`: the workspace saved its own chips.
    pub customized: bool,
    /// `defaults`: what "Reset to defaults" puts in the editor.
    pub defaults: Vec<String>,
    pub limits: Limits,
}

impl Default for SplashData {
    /// The first paint: the built-in chips, no name.
    fn default() -> Self {
        SplashData {
            examples: fallback_examples(),
            name_override: None,
            name_fallback: None,
            customized: false,
            defaults: fallback_examples(),
            limits: Limits::default(),
        }
    }
}

fn fallback_examples() -> Vec<String> {
    FALLBACK_EXAMPLES.iter().map(|s| (*s).to_owned()).collect()
}

/// `res.json()` of a 2xx answer, BOM dropped and lone surrogates kept;
/// `None` where the hook's chain rejects: not 2xx, not JSON, or `null`
/// (whose first member read throws).
fn answer(outcome: &FetchOutcome) -> Option<Value> {
    let FetchOutcome::Response { status, body } = outcome else {
        return None;
    };
    if !(200..300).contains(status) {
        return None;
    }
    let text = body.strip_prefix('\u{feff}').unwrap_or(body);
    js_string::parse(text).ok().filter(|d| !d.is_null())
}

/// `d.displayName?.[key] ?? null`, a non-string as none.
fn name_of(d: &Value, key: &str) -> Option<String> {
    d.get("displayName")
        .and_then(|n| n.get(key))
        .and_then(Value::as_str)
        .map(|s| js_string::lossy(s).into_owned())
}

/// `d[key]` when it is an array, each entry as `{s}` renders it.
fn list_of(d: &Value, key: &str) -> Option<Vec<String>> {
    match d.get(key) {
        Some(Value::Array(items)) => Some(items.iter().map(chip_text).collect()),
        _ => None,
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
    ///
    /// The rest of the state (T07b2d1): `defaults` is `d.defaults` when it
    /// is an array, else the built-in chips; `customized` is
    /// `!!d.customized`; the limits change only when all three are numbers.
    pub fn read(&mut self, outcome: &FetchOutcome) {
        let Some(d) = answer(outcome) else {
            return;
        };
        self.examples = list_of(&d, "examples").unwrap_or_else(fallback_examples);
        self.defaults = list_of(&d, "defaults").unwrap_or_else(fallback_examples);
        self.customized = d.get("customized").is_some_and(js::truthy);
        if let Some(l) = d.get("limits") {
            let num = |key: &str| l.get(key).and_then(Value::as_f64);
            if let (Some(max_len), Some(max_count), Some(name_max_len)) =
                (num("maxLen"), num("maxCount"), num("nameMaxLen"))
            {
                self.limits = Limits {
                    max_len,
                    max_count,
                    name_max_len,
                };
            }
        }
        self.name_override = name_of(&d, "override");
        self.name_fallback = name_of(&d, "fallback");
    }

    /// `save`'s answer (useSplashExamples.ts:107-131): `false` where it
    /// throws (not 2xx, not JSON, `null`), and the editor stays open with
    /// its draft. Otherwise the chips are `data.examples` when it is an
    /// array (else they stay), `customized` is `!!data.customized` and each
    /// name its field or none.
    pub fn read_saved(&mut self, outcome: &FetchOutcome) -> bool {
        let Some(d) = answer(outcome) else {
            return false;
        };
        if let Some(examples) = list_of(&d, "examples") {
            self.examples = examples;
        }
        self.settle_names(&d);
        true
    }

    /// `reset`'s answer (useSplashExamples.ts:133-151): as
    /// [`Self::read_saved`], but chips that aren't an array are the
    /// `defaults`.
    pub fn read_reset(&mut self, outcome: &FetchOutcome) -> bool {
        let Some(d) = answer(outcome) else {
            return false;
        };
        self.examples = list_of(&d, "examples").unwrap_or_else(|| self.defaults.clone());
        self.settle_names(&d);
        true
    }

    fn settle_names(&mut self, d: &Value) {
        self.customized = d.get("customized").is_some_and(js::truthy);
        self.name_override = name_of(d, "override");
        self.name_fallback = name_of(d, "fallback");
    }

    /// "Reset to defaults" shows: `customized || displayNameOverride` (an
    /// empty override is falsy).
    pub fn can_reset(&self) -> bool {
        self.customized || self.name_override.as_deref().is_some_and(|n| !n.is_empty())
    }

    /// "Add suggestion" shows, and adds: `draft.length < limits.maxCount`.
    pub fn can_add(&self, rows: usize) -> bool {
        (rows as f64) < self.limits.max_count
    }

    /// The toolbar's `{draft.length}/{limits.maxCount}`.
    pub fn count_label(&self, rows: usize) -> String {
        format!("{rows}/{}", js::number_to_string(self.limits.max_count))
    }
}

/// The editor's working copies (`draft` / `nameDraft`): taken when the
/// pencil opens it and again on Cancel, never re-read under the user's
/// keystrokes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SplashDraft {
    /// One entry per edit row, as typed.
    pub examples: Vec<String>,
    /// The name field, as typed.
    pub name: String,
}

impl SplashDraft {
    /// `startEdit` / `cancelEdit`: the chips, and the override or `""`.
    pub fn start(data: &SplashData) -> SplashDraft {
        SplashDraft {
            examples: data.examples.clone(),
            name: data.name_override.clone().unwrap_or_default(),
        }
    }

    /// `removeAt(i)`.
    pub fn remove_at(&mut self, i: usize) {
        if i < self.examples.len() {
            self.examples.remove(i);
        }
    }

    /// `addRow`: a blank row, unless the list is full.
    pub fn add_row(&mut self, data: &SplashData) -> bool {
        if !data.can_add(self.examples.len()) {
            return false;
        }
        self.examples.push(String::new());
        true
    }

    /// `resetToDefaults` after the reset landed: the defaults, no name.
    pub fn reset(&mut self, data: &SplashData) {
        self.examples = data.defaults.clone();
        self.name = String::new();
    }

    /// `commitEdit`'s body: the rows trimmed (JS `trim`) with the blank
    /// ones left out, and the name trimmed, or `null` when blank.
    pub fn save(&self) -> SplashSave {
        let name = js::trim(&self.name);
        SplashSave {
            examples: self
                .examples
                .iter()
                .map(|s| js::trim(s))
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
            display_name: (!name.is_empty()).then(|| name.to_owned()),
        }
    }
}

/// What Save sends: `save({ examples, displayName })`.
#[derive(Clone, Debug, PartialEq)]
pub struct SplashSave {
    pub examples: Vec<String>,
    pub display_name: Option<String>,
}

impl SplashSave {
    /// `JSON.stringify(next)`, in the literal's key order.
    pub fn body(&self) -> String {
        js::stringify(&json!({
            "examples": self.examples,
            "displayName": self.display_name,
        }))
    }
}

/// `save`'s `fetch("/api/splash-examples", { method: "PUT", headers: {
/// "content-type": "application/json" }, body })`.
pub fn save_request(save: &SplashSave) -> FetchRequest {
    FetchRequest {
        id: FetchId(0),
        method: "PUT",
        url: SPLASH_EXAMPLES_URL.into(),
        headers: vec![("content-type", "application/json")],
        body: Some(save.body()),
    }
}

/// `reset`'s `fetch("/api/splash-examples", { method: "DELETE" })`.
pub fn reset_request() -> FetchRequest {
    FetchRequest {
        id: FetchId(0),
        method: "DELETE",
        url: SPLASH_EXAMPLES_URL.into(),
        headers: Vec::new(),
        body: None,
    }
}

/// The `maxLength` a limit gives an input: React writes the number as the
/// attribute's text (`String(n)`), which HTML reads with its rules for
/// non-negative integers: leading digits after spaces and a sign, `None`
/// (no limit) for a negative number or no digits.
pub fn html_max_length(limit: f64) -> Option<usize> {
    let text = js::number_to_string(limit);
    let s = text.trim_start_matches([' ', '\t', '\n', '\u{c}', '\r']);
    let (negative, s) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let digits = s.bytes().take_while(u8::is_ascii_digit).collect::<Vec<_>>();
    if digits.is_empty() {
        return None;
    }
    let value = digits.iter().fold(0usize, |n, d| {
        n.saturating_mul(10).saturating_add(usize::from(d - b'0'))
    });
    if negative && value != 0 {
        return None;
    }
    Some(value)
}

/// UTF-16 units.
fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// An edit that leaves the field longer than `max` UTF-16 units, cut as
/// Chromium cuts a `maxLength` input's insertion (`TextFieldInputType`'s
/// `HandleBeforeTextInsertedEvent`): what was there and stays is kept, the
/// inserted text is cut to the room left (never between a surrogate
/// pair's halves). `old` is the field before the edit and `new` after it;
/// the inserted text is what `new` has between their common head and
/// tail. `None` when the edit fits (or only removed text); else the
/// field's text and the caret's byte offset after the kept insertion.
pub fn cap_insert(old: &str, new: &str, max: usize) -> Option<(String, usize)> {
    if units(new) <= max {
        return None;
    }
    let head = old
        .char_indices()
        .zip(new.chars())
        .take_while(|((_, a), b)| a == b)
        .last()
        .map_or(0, |((i, a), _)| i + a.len_utf8());
    let room_tail = old.len().min(new.len()) - head;
    let tail = old[head..]
        .chars()
        .rev()
        .zip(new[head..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .scan(0, |n, l| {
            *n += l;
            (*n <= room_tail).then_some(*n)
        })
        .last()
        .unwrap_or(0);
    let inserted = &new[head..new.len() - tail];
    let kept = units(&old[..head]) + units(&old[old.len() - tail..]);
    let room = max.saturating_sub(kept);
    let mut cut = 0;
    let mut used = 0;
    for c in inserted.chars() {
        if used + c.len_utf16() > room {
            break;
        }
        used += c.len_utf16();
        cut += c.len_utf8();
    }
    let text = format!(
        "{}{}{}",
        &new[..head],
        &inserted[..cut],
        &new[new.len() - tail..]
    );
    (text != new).then_some((text, head + cut))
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

/// A workspace's splash settings kept in memory, answered as
/// `app/api/splash-examples/route.ts` answers (its JSON key order, its
/// cleaning: `clean_examples`, the name trimmed and cut to 60 units). The
/// fixtures' server (T07b2d1): no account, so no fallback name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SplashMemory {
    /// The saved chips; `None` until a Save (the defaults, not customized).
    examples: Option<Vec<JsString>>,
    name: Option<JsString>,
}

impl SplashMemory {
    fn examples_json(&self) -> String {
        match &self.examples {
            Some(e) => json_array(e),
            None => json_array(&default_js()),
        }
    }

    fn name_json(&self) -> String {
        let over = self
            .name
            .as_ref()
            .map_or("null".to_owned(), JsString::to_json);
        format!(r#"{{"override":{over},"fallback":null}}"#)
    }

    /// `GET`.
    pub fn get(&self) -> String {
        format!(
            r#"{{"examples":{},"customized":{},"defaults":{},"limits":{{"maxLen":{SPLASH_EXAMPLE_MAX_LEN},"maxCount":{SPLASH_EXAMPLES_MAX},"nameMaxLen":{SPLASH_DISPLAY_NAME_MAX_LEN}}},"displayName":{}}}"#,
            self.examples_json(),
            self.examples.is_some(),
            json_array(&default_js()),
            self.name_json(),
        )
    }

    /// `PUT` with Save's body (both fields).
    pub fn put(&mut self, save: &SplashSave) -> String {
        let given: Vec<Value> = save
            .examples
            .iter()
            .map(|s| Value::String(s.clone()))
            .collect();
        self.examples = Some(clean_examples(&given));
        self.name = save
            .display_name
            .as_deref()
            .map(|n| JsString::from(n).trim().prefix(SPLASH_DISPLAY_NAME_MAX_LEN))
            .filter(|n| !n.is_empty());
        format!(
            r#"{{"examples":{},"customized":true,"displayName":{}}}"#,
            self.examples_json(),
            self.name_json(),
        )
    }

    /// `DELETE`.
    pub fn delete(&mut self) -> String {
        *self = SplashMemory::default();
        format!(
            r#"{{"examples":{},"customized":false,"displayName":{}}}"#,
            self.examples_json(),
            self.name_json(),
        )
    }
}

fn default_js() -> Vec<JsString> {
    FALLBACK_EXAMPLES
        .iter()
        .map(|s| JsString::from(*s))
        .collect()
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

    fn ok(body: &str) -> FetchOutcome {
        FetchOutcome::Response {
            status: 200,
            body: body.into(),
        }
    }

    #[test]
    fn the_fetch_reads_defaults_customized_and_limits() {
        let mut d = SplashData::default();
        assert_eq!(d.limits, Limits::default());
        assert!(!d.can_reset());
        d.read(&ok(
            r#"{"examples":["a"],"customized":1,"defaults":["x","y"],"limits":{"maxLen":5,"maxCount":2.5,"nameMaxLen":3},"displayName":{"override":null,"fallback":null}}"#,
        ));
        assert_eq!(d.defaults, ["x", "y"]);
        assert!(d.customized && d.can_reset());
        assert_eq!(
            d.limits,
            Limits {
                max_len: 5.,
                max_count: 2.5,
                name_max_len: 3.
            }
        );
        // `draft.length < limits.maxCount`, as JS numbers compare.
        assert!(d.can_add(2) && !d.can_add(3));
        assert_eq!(d.count_label(2), "2/2.5");
        // A limit that isn't a number keeps all three; `!!""` is false.
        d.read(&ok(
            r#"{"customized":"","limits":{"maxLen":9,"maxCount":"12","nameMaxLen":9}}"#,
        ));
        assert_eq!(d.limits.max_len, 5.);
        assert!(!d.customized);
        assert_eq!(d.defaults, FALLBACK_EXAMPLES);
        // An override alone shows Reset; an empty one doesn't.
        d.name_override = Some("Ada".into());
        assert!(d.can_reset());
        d.name_override = Some(String::new());
        assert!(!d.can_reset());
    }

    #[test]
    fn a_save_or_reset_answer_settles_the_state_or_fails() {
        let mut d = SplashData {
            defaults: vec!["d1".into()],
            ..SplashData::default()
        };
        assert!(d.read_saved(&ok(
            r#"{"examples":["s1","\ud800"],"customized":true,"displayName":{"override":"Ada","fallback":"Bo"}}"#
        )));
        assert_eq!(d.examples, ["s1", "\u{FFFD}"]);
        assert!(d.customized);
        assert_eq!(
            (d.name_override.as_deref(), d.name_fallback.as_deref()),
            (Some("Ada"), Some("Bo"))
        );
        // Not an array: the chips stay (save) or are the defaults (reset).
        assert!(d.read_saved(&ok(r#"{"examples":null}"#)));
        assert_eq!(d.examples, ["s1", "\u{FFFD}"]);
        assert!(!d.customized && d.name_override.is_none() && d.name_fallback.is_none());
        assert!(d.read_reset(&ok("5")));
        assert_eq!(d.examples, ["d1"]);
        // Rejections change nothing.
        for o in [
            FetchOutcome::Failed("Failed to fetch".into()),
            FetchOutcome::Response {
                status: 400,
                body: r#"{"error":"invalid JSON"}"#.into(),
            },
            ok("{"),
            ok("null"),
        ] {
            let before = d.clone();
            assert!(!d.read_saved(&o), "{o:?}");
            assert!(!d.read_reset(&o), "{o:?}");
            assert_eq!(d, before);
        }
    }

    #[test]
    fn the_draft_trims_and_drops_blanks_and_sends_the_hooks_body() {
        let data = SplashData {
            name_override: Some("Ada".into()),
            ..SplashData::default()
        };
        let mut draft = SplashDraft::start(&data);
        assert_eq!(draft.examples, FALLBACK_EXAMPLES);
        assert_eq!(draft.name, "Ada");
        draft.examples[1] = "  \u{feff}Ship \"it\"\u{a0}".into();
        draft.examples[2] = " \t ".into();
        draft.remove_at(0);
        draft.remove_at(9);
        draft.name = " \u{85}Bo\n".into();
        let save = draft.save();
        assert_eq!(
            save,
            SplashSave {
                examples: vec![
                    "Ship \"it\"".into(),
                    "Find performance bottlenecks and suggest fixes".into()
                ],
                // JS `trim` keeps U+0085.
                display_name: Some("\u{85}Bo".into()),
            }
        );
        // `JSON.stringify` writes U+0085 as itself.
        assert_eq!(
            save.body(),
            "{\"examples\":[\"Ship \\\"it\\\"\",\"Find performance bottlenecks and suggest fixes\"],\"displayName\":\"\u{85}Bo\"}"
        );
        draft.name = "   ".into();
        assert_eq!(draft.save().display_name, None);
        assert!(draft.save().body().ends_with(r#""displayName":null}"#));
        let req = save_request(&draft.save());
        assert_eq!(
            (req.method, req.url.as_str(), req.headers.as_slice()),
            (
                "PUT",
                SPLASH_EXAMPLES_URL,
                &[("content-type", "application/json")][..]
            )
        );
        let req = reset_request();
        assert_eq!(
            (req.method, req.url.as_str(), req.headers.len(), req.body),
            ("DELETE", SPLASH_EXAMPLES_URL, 0, None)
        );
        // Add stops at the limit; reset takes the defaults and no name.
        let full = SplashData {
            limits: Limits {
                max_count: 3.,
                ..Limits::default()
            },
            defaults: vec!["d".into()],
            ..SplashData::default()
        };
        let mut draft = SplashDraft::start(&full);
        draft.remove_at(0);
        draft.remove_at(0);
        assert!(draft.add_row(&full));
        assert!(!draft.add_row(&full));
        assert_eq!(draft.examples.len(), 3);
        assert_eq!(draft.examples[2], "");
        draft.reset(&full);
        assert_eq!(
            draft,
            SplashDraft {
                examples: vec!["d".into()],
                name: String::new()
            }
        );
    }

    #[test]
    fn max_length_reads_the_attribute_as_html_does() {
        assert_eq!(html_max_length(240.), Some(240));
        assert_eq!(html_max_length(0.), Some(0));
        assert_eq!(html_max_length(2.9), Some(2));
        // `String(1e21)` is "1e+21".
        assert_eq!(html_max_length(1e21), Some(1));
        assert_eq!(html_max_length(-0.), Some(0));
        assert_eq!(html_max_length(-1.), None);
        assert_eq!(html_max_length(-0.5), Some(0));
        assert_eq!(html_max_length(f64::NAN), None);
    }

    #[test]
    fn an_insertion_past_max_length_is_cut_as_chromium_cuts_it() {
        // Fits: nothing to do.
        assert_eq!(cap_insert("abc", "abcd", 4), None);
        // Typed at the end of a full field: refused.
        assert_eq!(cap_insert("abcd", "abcde", 4), Some(("abcd".into(), 4)));
        // Typed in the middle: refused there, the end kept.
        assert_eq!(cap_insert("abcd", "abXcd", 4), Some(("abcd".into(), 2)));
        // A paste cut to the room left, the caret after what was kept.
        assert_eq!(cap_insert("ab", "aXYZb", 4), Some(("aXYb".into(), 3)));
        // Over a selection: its room counts.
        assert_eq!(cap_insert("abcd", "aXYZd", 4), Some(("aXYd".into(), 3)));
        // Never half a pair: UTF-16 units, the pair dropped whole.
        assert_eq!(
            cap_insert("abc", "abc\u{1F600}", 4),
            Some(("abc".into(), 3))
        );
        assert_eq!(
            cap_insert("ab", "ab\u{1F600}\u{1F600}", 4),
            Some(("ab\u{1F600}".into(), 6))
        );
        // A field already past the limit (a longer saved chip) can lose
        // text, never gain it.
        assert_eq!(cap_insert("abcdef", "abcde", 4), None);
        assert_eq!(
            cap_insert("abcdef", "abcdefg", 4),
            Some(("abcdef".into(), 6))
        );
        // A repeated letter: the head and tail don't overlap.
        assert_eq!(cap_insert("aa", "aaa", 2), Some(("aa".into(), 2)));
    }

    #[test]
    fn memory_answers_as_the_route() {
        let mut m = SplashMemory::default();
        let defaults = r#"["Check for security vulnerabilities in the latest git commit","Improve test coverage","Find TODO comments in the codebase","Find performance bottlenecks and suggest fixes"]"#;
        assert_eq!(
            m.get(),
            format!(
                r#"{{"examples":{defaults},"customized":false,"defaults":{defaults},"limits":{{"maxLen":240,"maxCount":12,"nameMaxLen":60}},"displayName":{{"override":null,"fallback":null}}}}"#
            )
        );
        let long = "x".repeat(300);
        let put = m.put(&SplashSave {
            examples: vec![" a ".into(), "".into(), long.clone()],
            display_name: Some(format!("  {}", "n".repeat(70))),
        });
        let name = "n".repeat(60);
        let cut = "x".repeat(240);
        assert_eq!(
            put,
            format!(
                r#"{{"examples":["a","{cut}"],"customized":true,"displayName":{{"override":"{name}","fallback":null}}}}"#
            )
        );
        assert!(
            m.get()
                .starts_with(&format!(r#"{{"examples":["a","{cut}"],"customized":true,"#))
        );
        let mut d = SplashData::default();
        d.read(&ok(&m.get()));
        assert_eq!(d.examples, ["a", cut.as_str()]);
        assert_eq!(d.name_override.as_deref(), Some(name.as_str()));
        // A blank name clears it.
        m.put(&SplashSave {
            examples: vec![],
            display_name: Some(" ".into()),
        });
        assert!(m.get().contains(r#""displayName":{"override":null,"#));
        assert_eq!(
            m.delete(),
            format!(
                r#"{{"examples":{defaults},"customized":false,"displayName":{{"override":null,"fallback":null}}}}"#
            )
        );
        assert_eq!(m, SplashMemory::default());
    }
}
