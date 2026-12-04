//! The status line's seams (U09c) as data, each rule citing its TS line:
//! the done time's clock settings (`lib/shared/time-format.ts`,
//! `formatClockTime`), the workspace chip and its switcher
//! (`StatusLine.tsx`'s `WorkspaceChip`, `useWorkspaces().select`), the
//! session picker (`SessionPicker.tsx`, ChatSurface's `pickerSessions`),
//! the agent picker's menu (`StatusLine.tsx`'s `AgentPicker`), the focus
//! toggle and copy session ID. The notification menu is [`crate::notify`],
//! the verbosity selector [`crate::verbose`]. No GPUI.

use claudius_agent::js;
use claudius_client::effect::FetchOutcome;
use claudius_core::js_string;
use serde_json::Value;

// ------------------------------------------------------------- the clock

/// `ClockOptions.hourCycle` (time-format.ts:20).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HourCycle {
    /// `"h12"`: `9:05 PM`.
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
/// zone or link (ASCII case-insensitive, from the system's tz database),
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
        return jiff::tz::TimeZone::get(iana).ok();
    }
    jiff::tz::TimeZone::get(tz).ok()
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

// ------------------------------------------------------ the workspace chip

/// A workspace's mark (`WorkspaceIcon.tsx`), drawn at 16 px.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    /// `workspace.icon.letter || name.charAt(0).toUpperCase() || "?"` on
    /// `icon.color`.
    Letter { letter: String, color: String },
    /// A customization: the wand on the letter icon's color, else the
    /// accent (`None`).
    Wand { color: Option<String> },
    /// An uploaded image (`/api/workspaces/<id>/icon`), the letter on the
    /// accent until the host has it.
    Image { letter: String },
}

/// A workspace as the chip and its menu read it (`Workspace`).
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceEntry {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub mark: Mark,
    /// `workspace.defaults` (the notification and verbosity prefs).
    pub defaults: Value,
}

/// The chip's tooltip (StatusLine.tsx:766).
pub fn workspace_title(w: &WorkspaceEntry) -> String {
    format!(
        "Workspace: {}\n{}\n\nClick to switch workspace.",
        w.name, w.root_path
    )
}

/// The switcher's heading (StatusLine.tsx:788).
pub const WORKSPACE_MENU_HEADER: &str = "Switch workspace";

/// A row of the switcher.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceRow {
    pub entry: WorkspaceEntry,
    /// `w.id === (activeId ?? workspace.id)`: checked, and a click only
    /// closes the menu.
    pub active: bool,
}

/// The switcher's rows (StatusLine.tsx:791): every workspace, the active
/// one (`activeId`, else the chip's) checked.
pub fn workspace_rows(
    items: &[WorkspaceEntry],
    active_id: Option<&str>,
    workspace: &WorkspaceEntry,
) -> Vec<WorkspaceRow> {
    let active = active_id.unwrap_or(&workspace.id);
    items
        .iter()
        .map(|w| WorkspaceRow {
            entry: w.clone(),
            active: w.id == active,
        })
        .collect()
}

/// Where `select(id, route)` lands (useWorkspaces.ts:164): `route` as is
/// when it already starts with `/<id>` (a plain prefix test), else under
/// the workspace (`/` is its root).
pub fn select_target(id: &str, route: &str) -> String {
    if route.starts_with(&format!("/{id}")) {
        route.to_owned()
    } else if route == "/" {
        format!("/{id}")
    } else {
        format!("/{id}{route}")
    }
}

/// The chip's switch target (StatusLine.tsx:801): `select(w.id,
/// "/workspace")`.
pub fn workspace_switch_url(id: &str) -> String {
    select_target(id, "/workspace")
}

// ------------------------------------------------------- the session picker

/// The picker's trigger (SessionPicker.tsx:61): `Session <first 8 UTF-16
/// units>`, or an em dash with no session.
pub fn session_label(current: Option<&str>) -> String {
    match current.filter(|c| !c.is_empty()) {
        Some(c) => format!("Session {}", slice16(c, 8)),
        None => "\u{2014}".into(),
    }
}

/// The trigger's tooltip (SessionPicker.tsx:72).
pub fn session_title(current: Option<&str>) -> String {
    match current.filter(|c| !c.is_empty()) {
        Some(c) => format!("Session {c}"),
        None => "Switch session".into(),
    }
}

/// `s.slice(0, n)` in UTF-16 units.
fn slice16(s: &str, n: usize) -> String {
    let u = js_string::units(s);
    js_string::from_units(&u[..u.len().min(n)])
}

/// `cwdBasename(cwd)` (SessionPicker.tsx:157): the last non-empty
/// segment, else the path as is.
pub fn cwd_basename(cwd: &str) -> String {
    cwd.split('/')
        .rfind(|s| !s.is_empty())
        .unwrap_or(cwd)
        .to_owned()
}

/// `pickerSessions` (ChatSurface.tsx:2274): the sessions in the
/// workspace's root, and the bound one wherever it is; none without a
/// root.
pub fn picker_sessions(
    sessions: &[Value],
    session_id: Option<&str>,
    context_root: Option<&str>,
) -> Vec<Value> {
    let Some(root) = context_root.filter(|r| !r.is_empty()) else {
        return Vec::new();
    };
    sessions
        .iter()
        .filter(|s| {
            s.get("cwd").and_then(Value::as_str) == Some(root)
                || (session_id.is_some() && s.get("id").and_then(Value::as_str) == session_id)
        })
        .cloned()
        .collect()
}

/// A row of the session picker (SessionPicker.tsx:96).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRow {
    pub id: String,
    /// `s.title?.trim()`, `None` for the italic "Untitled".
    pub title: Option<String>,
    /// `<id8> · <cwd basename> · <model> · <account>`.
    pub meta: String,
    /// The bound session: highlighted with a dot; a click only closes.
    pub active: bool,
}

/// The picker's rows. The account label shows with two or more accounts
/// configured.
pub fn session_rows(
    sessions: &[Value],
    current: Option<&str>,
    accounts_configured: f64,
) -> Vec<SessionRow> {
    let show_accounts = accounts_configured > 1.0;
    sessions
        .iter()
        .map(|s| {
            let id = js::to_string(s.get("id"));
            let field = |k: &str| s.get(k).filter(|v| js::truthy(v));
            let mut meta = slice16(&id, 8);
            if let Some(cwd) = field("cwd").and_then(Value::as_str) {
                meta.push_str(&format!(" \u{b7} {}", cwd_basename(cwd)));
            }
            if let Some(m) = field("model") {
                meta.push_str(&format!(" \u{b7} {}", js::to_string(Some(m))));
            }
            if show_accounts && let Some(a) = field("accountLabel") {
                meta.push_str(&format!(" \u{b7} {}", js::to_string(Some(a))));
            }
            let title = s
                .get("title")
                .and_then(Value::as_str)
                .map(js::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned);
            SessionRow {
                active: current == Some(id.as_str()),
                id,
                title,
                meta,
            }
        })
        .collect()
}

/// The picker's heading (SessionPicker.tsx:85).
pub fn sessions_header(n: usize) -> String {
    format!("Sessions ({n})")
}

/// "View all sessions"' link (SessionPicker.tsx:140).
pub const ALL_SESSIONS_URL: &str = "/sessions";

// ------------------------------------------------------- the agent picker

/// An agent the menu lists (`AgentEntry`, StatusLine.tsx:937).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentEntry {
    pub name: String,
    /// Shown when truthy.
    pub description: Option<String>,
    pub model: Option<String>,
}

/// The agent list's request (StatusLine.tsx:983):
/// `/api/sessions/<encodeURIComponent(id)>/agents`, none without a session.
pub fn agents_url(session_id: Option<&str>) -> Option<String> {
    let id = session_id.filter(|s| !s.is_empty())?;
    Some(format!(
        "/api/sessions/{}/agents",
        js_string::encode_uri_component(id)?
    ))
}

/// The reply (StatusLine.tsx:984): `r.ok ? r.json() : null`, then
/// `d?.agents ?? []`; a failed fetch or a body that isn't JSON lists none.
/// A list that isn't an array lists none (the TS's `.map` would throw).
pub fn agents_from(outcome: &FetchOutcome) -> Vec<AgentEntry> {
    let FetchOutcome::Response { body, .. } = outcome else {
        return Vec::new();
    };
    if !outcome.ok() {
        return Vec::new();
    }
    let text = body.strip_prefix('\u{feff}').unwrap_or(body);
    let Ok(d) = js_string::parse(text) else {
        return Vec::new();
    };
    let opt = |a: &Value, k: &str| {
        a.get(k)
            .filter(|v| js::truthy(v))
            .map(|v| js::to_string(Some(v)))
    };
    js::prop(Some(&d), "agents")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|a| AgentEntry {
                    name: js::to_string(a.get("name")),
                    description: opt(a, "description"),
                    model: opt(a, "model"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The menu's heading (StatusLine.tsx:1020).
pub const AGENT_MENU_HEADER: &str = "Switch main-thread agent";
/// The reset row (StatusLine.tsx:1041).
pub const AGENT_DEFAULT_LABEL: &str = "General purpose (default)";
pub const AGENT_DEFAULT_NOTE: &str = "Reset to the default Claude Code agent";
/// While the list loads (StatusLine.tsx:1046).
pub const AGENTS_LOADING: &str = "Loading agents\u{2026}";
/// An empty list (StatusLine.tsx:1083).
pub const AGENTS_NONE: &str = "No additional agents found for this session.";

/// Which row is checked: the reset row for the default agent (`null`),
/// else the agent of that name.
pub fn agent_checked(current: Option<&str>, row: Option<&str>) -> bool {
    current == row
}

// ------------------------------------------------- focus and copy session ID

/// `FocusLevel` (useFocusMode.ts:24).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Off,
    Focus,
    Zen,
}

impl Focus {
    /// `data-focus-level`.
    pub fn as_str(self) -> &'static str {
        match self {
            Focus::Off => "off",
            Focus::Focus => "focus",
            Focus::Zen => "zen",
        }
    }

    /// The toggle's tooltip (StatusLine.tsx:640).
    pub fn title(self) -> &'static str {
        match self {
            Focus::Off => {
                "Focus mode \u{2014} hide the nav rail & activity panel and switch chat to ultra-compact (\u{2318}.)"
            }
            Focus::Focus => {
                "Zen mode \u{2014} also hide the workspace rail and every other header control (\u{2318}.)"
            }
            Focus::Zen => {
                "Exit Zen mode \u{2014} restore the full UI and your chat verbosity (\u{2318}.)"
            }
        }
    }

    /// The toggle's label (StatusLine.tsx:658): always shown in zen (the
    /// only control left), else on a wide row.
    pub fn label(self) -> &'static str {
        if self == Focus::Zen {
            "Zen Mode"
        } else {
            "Focus"
        }
    }

    /// Highlighted (`aria-pressed`) while not off.
    pub fn pressed(self) -> bool {
        self != Focus::Off
    }
}

/// How long "Copied" shows (StatusLine.tsx:1098).
pub const COPIED_MS: u64 = 1_500;

/// Copy session ID's tooltip (StatusLine.tsx:1104).
pub fn copy_title(session_id: &str) -> String {
    format!("Copy session ID: {session_id}")
}

/// Its label (StatusLine.tsx:1121).
pub fn copy_label(copied: bool) -> &'static str {
    if copied { "Copied" } else { "Copy session ID" }
}
