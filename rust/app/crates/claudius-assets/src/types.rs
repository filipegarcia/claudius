//! The Assets page's data as it reads it (`AssetRow`, `UseRow`, `Scope`,
//! `TypeFilter` of `lib/server/asset-list.ts`), and the page's formats:
//! `fmtSize` (FileGrid.tsx:13, FileDetail.tsx:17), `fmtTime`
//! (FileDetail.tsx:23: `toLocaleString()`, en-US in the local zone, as the
//! desktop app runs), the Dimensions row (FileDetail.tsx:93) and the URL
//! encodings the requests use (`URLSearchParams`, `encodeURIComponent`).

use chrono::{DateTime, Datelike as _, TimeZone, Timelike as _};
use claudius_agent::js;
use serde_json::Value;

/// `Scope` (asset-list.ts:19): the list's `scope` param.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Project,
    Account,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Project => "project",
            Scope::Account => "account",
        }
    }
}

/// The header's `ScopeToggle` sides (`components/nav/ScopeToggle.tsx`):
/// `value={scope === "project" ? "workspace" : "account"}` (page.tsx:46).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IaScope {
    Workspace,
    Account,
}

impl IaScope {
    pub fn label(self) -> &'static str {
        match self {
            IaScope::Workspace => "Workspace",
            IaScope::Account => "Account",
        }
    }

    /// The toggle's side for a scope.
    pub fn of(scope: Scope) -> IaScope {
        match scope {
            Scope::Project => IaScope::Workspace,
            Scope::Account => IaScope::Account,
        }
    }

    /// `onChange={(s) => setScope(s === "workspace" ? "project" : "account")}`.
    pub fn scope(self) -> Scope {
        match self {
            IaScope::Workspace => Scope::Project,
            IaScope::Account => Scope::Account,
        }
    }
}

/// `TypeFilter` (asset-list.ts:20).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeFilter {
    All,
    Image,
    File,
}

impl TypeFilter {
    /// The filter buttons, in the page's order (page.tsx:61).
    pub const ORDER: [TypeFilter; 3] = [TypeFilter::All, TypeFilter::Image, TypeFilter::File];

    /// The param value, which is also the button's label.
    pub fn as_str(self) -> &'static str {
        match self {
            TypeFilter::All => "all",
            TypeFilter::Image => "image",
            TypeFilter::File => "file",
        }
    }
}

/// `AssetRow` (asset-list.ts:6) as the page reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetRow {
    pub hash: String,
    pub media_type: String,
    pub size_bytes: f64,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub first_seen_ms: f64,
    pub last_seen_ms: f64,
    pub uses: f64,
    /// The cwd the row was read from (the encoded project folder's name on
    /// the Account scope, asset-list.ts:122).
    pub cwd: Option<String>,
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

impl AssetRow {
    /// One row of the JSON (`undefined` keys are absent; a missing number
    /// reads as 0, a missing string as "").
    pub fn from_json(v: &Value) -> AssetRow {
        AssetRow {
            hash: text(v, "hash").unwrap_or_default(),
            media_type: text(v, "mediaType").unwrap_or_default(),
            size_bytes: num(v, "sizeBytes").unwrap_or(0.0),
            width: num(v, "width"),
            height: num(v, "height"),
            first_seen_ms: num(v, "firstSeenMs").unwrap_or(0.0),
            last_seen_ms: num(v, "lastSeenMs").unwrap_or(0.0),
            uses: num(v, "uses").unwrap_or(0.0),
            cwd: text(v, "cwd"),
        }
    }

    /// `a.mediaType.startsWith("image/")` (FileGrid.tsx:30).
    pub fn is_image(&self) -> bool {
        self.media_type.starts_with("image/")
    }

    /// `a.mediaType === "application/pdf"`: the tile's `FileText` icon,
    /// else `File` (FileGrid.tsx:51).
    pub fn is_pdf(&self) -> bool {
        self.media_type == "application/pdf"
    }

    /// `a.hash.slice(0, n)` (UTF-16 units).
    pub fn short_hash(&self, n: usize) -> String {
        slice_units(&self.hash, n)
    }

    /// `a.cwd ?? cwd`: the cwd its requests go to (FileGrid.tsx:31,
    /// FileDetail.tsx:28).
    pub fn effective_cwd(&self, page_cwd: &str) -> String {
        self.cwd.clone().unwrap_or_else(|| page_cwd.to_owned())
    }

    /// The tile's key (`a.hash + (a.cwd ?? "")`).
    pub fn key(&self) -> String {
        format!("{}{}", self.hash, self.cwd.as_deref().unwrap_or(""))
    }

    /// The overlay's title: `asset.hash.slice(0, 16) + "…"`.
    pub fn title(&self) -> String {
        format!("{}\u{2026}", self.short_hash(16))
    }

    /// The overlay's subtitle: `${mediaType} · ${fmtSize(sizeBytes)}`.
    pub fn subtitle(&self) -> String {
        format!("{} \u{b7} {}", self.media_type, fmt_size(self.size_bytes))
    }

    /// The Dimensions row (FileDetail.tsx:93): `(asset.width ||
    /// asset.height) && <Row>`. A falsy width and a height of 0 leave the
    /// `0` itself in the list, as React renders it.
    pub fn dimensions(&self) -> Dimensions {
        let truthy = |v: Option<f64>| v.is_some_and(|n| n != 0.0);
        if truthy(self.width) || truthy(self.height) {
            let side = |v: Option<f64>| v.map_or_else(|| "?".to_owned(), js::number_to_string);
            Dimensions::Row(format!("{} \u{d7} {}", side(self.width), side(self.height)))
        } else if self.height == Some(0.0) {
            Dimensions::Zero
        } else {
            Dimensions::None
        }
    }
}

/// What the Dimensions slot of the detail's list shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dimensions {
    /// The row, its value (`640 × 480`, `? × 480`).
    Row(String),
    /// No row.
    None,
    /// React's `{0}`: the text `0`.
    Zero,
}

/// `UseRow` (useAssets.ts:6).
#[derive(Clone, Debug, PartialEq)]
pub struct UseRow {
    pub session_id: String,
    pub message_uuid: String,
    pub ordinal: f64,
    pub occurred_ms: f64,
}

impl UseRow {
    pub fn from_json(v: &Value) -> UseRow {
        UseRow {
            session_id: text(v, "sessionId").unwrap_or_default(),
            message_uuid: text(v, "messageUuid").unwrap_or_default(),
            ordinal: num(v, "ordinal").unwrap_or(0.0),
            occurred_ms: num(v, "occurredMs").unwrap_or(0.0),
        }
    }

    /// The link's session: `u.sessionId.slice(0, 8)…` (FileDetail.tsx:121).
    pub fn short_session(&self) -> String {
        format!("{}\u{2026}", slice_units(&self.session_id, 8))
    }

    /// `#${ordinal} · ${fmtTime(occurredMs)}` (FileDetail.tsx:123).
    pub fn detail<Tz: TimeZone>(&self, tz: &Tz) -> String {
        format!(
            "#{} \u{b7} {}",
            js::number_to_string(self.ordinal),
            locale_string(tz, self.occurred_ms)
        )
    }

    /// The link: `/?session=${sessionId}&at=${messageUuid}` (as written,
    /// not encoded: FileDetail.tsx:117).
    pub fn href(&self) -> String {
        format!("/?session={}&at={}", self.session_id, self.message_uuid)
    }
}

/// The uses heading: `Appears in ${uses?.length ?? 0} message${uses?.length
/// === 1 ? "" : "s"}` (FileDetail.tsx:104), drawn upper-cased.
pub fn appears_in(uses: Option<&[UseRow]>) -> String {
    let n = uses.map_or(0, <[UseRow]>::len);
    format!("Appears in {n} message{}", if n == 1 { "" } else { "s" })
}

/// `s.slice(0, n)` in UTF-16 units (half a surrogate pair is dropped
/// here: it would draw as U+FFFD).
pub fn slice_units(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for c in s.chars() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        out.push(c);
    }
    out
}

/// `Number.prototype.toFixed(digits)`: the exact value rounded to `digits`
/// places, a tie going to the larger magnitude (claudius-cost's port).
pub fn to_fixed(x: f64, digits: u32) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    let (sign, a) = if x < 0.0 { ("-", -x) } else { ("", x + 0.0) };
    if a.is_infinite() {
        return format!("{sign}Infinity");
    }
    if a >= 1e21 {
        return format!("{sign}{}", js::number_to_string(a));
    }
    // A tie is `a = j / 2^(digits + 1)` with `j` odd: Rust's `{:.N}` rounds
    // it to even, JS up.
    let scaled = a * 2f64.powi(digits as i32 + 1);
    let body = if scaled.fract() == 0.0 && scaled % 2.0 == 1.0 {
        let n = ((scaled as u128) * 5u128.pow(digits)).div_ceil(2);
        let s = format!("{n:0>width$}", width = digits as usize + 1);
        let (int, frac) = s.split_at(s.len() - digits as usize);
        if digits == 0 {
            int.to_owned()
        } else {
            format!("{int}.{frac}")
        }
    } else {
        format!("{a:.prec$}", prec = digits as usize)
    };
    format!("{sign}{body}")
}

/// `fmtSize(n)` (FileGrid.tsx:13 and FileDetail.tsx:17, the same).
pub fn fmt_size(n: f64) -> String {
    if n < 1024.0 {
        format!("{} B", js::number_to_string(n))
    } else if n < 1024.0 * 1024.0 {
        format!("{} KB", to_fixed(n / 1024.0, 1))
    } else {
        format!("{} MB", to_fixed(n / 1024.0 / 1024.0, 1))
    }
}

fn at<Tz: TimeZone>(tz: &Tz, ms: f64) -> Option<DateTime<Tz>> {
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return None;
    }
    tz.timestamp_millis_opt(ms as i64).single()
}

/// `new Date(ms).toLocaleString()` in en-US: `11/26/2026, 8:00:00 PM`.
pub fn locale_string<Tz: TimeZone>(tz: &Tz, ms: f64) -> String {
    let Some(d) = at(tz, ms) else {
        return "Invalid Date".into();
    };
    let (pm, h) = d.hour12();
    format!(
        "{}/{}/{}, {h}:{:02}:{:02} {}",
        d.month(),
        d.day(),
        d.year(),
        d.minute(),
        d.second(),
        if pm { "PM" } else { "AM" }
    )
}

/// `encodeURIComponent` (a lone surrogate can't be in a Rust string).
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// One `URLSearchParams` value as `toString()` writes it
/// (`application/x-www-form-urlencoded`: a space is `+`).
pub fn form_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"*-._".contains(&b) {
            out.push(char::from(b));
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `new URLSearchParams(pairs).toString()`.
pub fn search_params(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}
