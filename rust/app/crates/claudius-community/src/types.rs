//! The community chat's wire types and pure helpers, as the React page
//! reads them:
//!
//! - [`Room`], [`Message`] and the stream's [`ChatEvent`]s
//!   (`lib/shared/community.ts`), read from JSON as leniently as the TS
//!   casts (`as Room[]`): a missing field is what the page would see
//!   (`undefined`), never an error;
//! - [`is_valid_nick`] and [`MAX_BODY_LEN`] (community.ts:203-214);
//! - [`merge_replay_messages`] (`lib/client/merge-replay-messages.ts`);
//! - [`linkify_urls`] (`lib/client/linkify-urls.ts`), [`format_time`]
//!   (Message.tsx:178) and [`sort_members`] (MembersList.tsx:38).

use std::cmp::Ordering;
use std::sync::LazyLock;

use chrono::{DateTime, Datelike as _, TimeZone, Timelike as _};
use claudius_agent::js;
use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use serde_json::{Map, Value, json};

/// `MAX_BODY_LEN` (community.ts:204): the composer's `maxLength`.
pub const MAX_BODY_LEN: usize = 2000;
/// The nickname input's `maxLength` (NicknameModal.tsx:63).
pub const NICK_MAX_LEN: usize = 20;
/// NicknameModal.tsx:31: the error under an invalid nickname.
pub const NICK_ERROR: &str =
    "1\u{2013}20 chars \u{b7} letters, numbers, _ and - \u{b7} not a reserved name";
/// `REPLAY_LIMIT` / the backfill page size (use-community.ts:588, :604).
pub const PAGE_SIZE: usize = 50;
/// `AUTO_BACKFILL_MIN_RECENT` (use-community.ts:639).
pub const AUTO_BACKFILL_MIN_RECENT: usize = 50;
/// `MESSAGES_CACHE_MAX_PER_ROOM` (community-messages-cache.ts:26).
pub const CACHE_MAX_PER_ROOM: usize = 200;

/// `RESERVED_NICKS` (community.ts:206).
const RESERVED_NICKS: [&str; 6] = ["admin", "claudius", "system", "mod", "moderator", "root"];

/// `Room`.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub slug: String,
    /// `name`; `None` when absent or null (`?.name ?? "#slug"` then falls
    /// through).
    pub name: Option<String>,
    pub description: Option<String>,
}

/// `Message`. `created_at` is NaN when absent (the TS's `undefined`
/// arithmetic); `deleted_at` is `Some` when not null / absent (`!= null`).
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: String,
    pub room_slug: String,
    pub nick: String,
    pub body: String,
    pub is_admin: bool,
    pub created_at: f64,
    pub deleted_at: Option<f64>,
}

impl Message {
    /// `message.deletedAt != null`.
    pub fn is_deleted(&self) -> bool {
        self.deleted_at.is_some()
    }

    /// The message as the cache writes it (`JSON.stringify`, the wire
    /// order).
    pub fn to_json(&self) -> Value {
        let num = |n: f64| {
            serde_json::Number::from_f64(n)
                .map(Value::Number)
                .unwrap_or(Value::Null)
        };
        json!({
            "id": self.id,
            "roomSlug": self.room_slug,
            "nick": self.nick,
            "body": self.body,
            "isAdmin": self.is_admin,
            "createdAt": num(self.created_at),
            "deletedAt": self.deleted_at.map_or(Value::Null, num),
        })
    }
}

/// `String(v)`, `""` for absent / null (where the page prints a field
/// that should be a string).
fn text(m: &Map<String, Value>, key: &str) -> String {
    match m.get(key) {
        None | Some(Value::Null) => String::new(),
        v => js::to_string(v),
    }
}

/// A string field, `None` when absent or null.
fn opt_text(m: &Map<String, Value>, key: &str) -> Option<String> {
    match m.get(key) {
        None | Some(Value::Null) => None,
        v => Some(js::to_string(v)),
    }
}

fn number(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// One room of `/rooms`' `rooms` (anything not an object is dropped).
pub fn room_of(v: &Value) -> Option<Room> {
    let m = v.as_object()?;
    Some(Room {
        slug: text(m, "slug"),
        name: opt_text(m, "name"),
        description: opt_text(m, "description"),
    })
}

/// One message (anything not an object is dropped).
pub fn message_of(v: &Value) -> Option<Message> {
    let m = v.as_object()?;
    Some(Message {
        id: text(m, "id"),
        room_slug: text(m, "roomSlug"),
        nick: text(m, "nick"),
        body: text(m, "body"),
        is_admin: m.get("isAdmin").is_some_and(js::truthy),
        created_at: number(m.get("createdAt")),
        deleted_at: match m.get("deletedAt") {
            None | Some(Value::Null) => None,
            v => Some(number(v)),
        },
    })
}

/// An array of messages (`[]` for anything that isn't one).
pub fn messages_of(v: Option<&Value>) -> Vec<Message> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(message_of).collect())
        .unwrap_or_default()
}

/// `/rooms`' answer: `data.rooms`.
pub fn rooms_of(v: &Value) -> Vec<Room> {
    v.get("rooms")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(room_of).collect())
        .unwrap_or_default()
}

/// The kill switch (`communityState`, use-community.ts:340).
#[derive(Clone, Debug, PartialEq)]
pub struct CommunityState {
    pub enabled: bool,
    /// The reason when truthy (the banner prints it only then).
    pub reason: Option<String>,
}

impl Default for CommunityState {
    fn default() -> Self {
        CommunityState {
            enabled: true,
            reason: None,
        }
    }
}

/// A stream frame (`ChatEvent`, community.ts:157).
#[derive(Clone, Debug, PartialEq)]
pub enum ChatEvent {
    Replay {
        messages: Vec<Message>,
        pinned: Option<String>,
    },
    RoomReplaced {
        messages: Vec<Message>,
        pinned: Option<String>,
    },
    Message(Message),
    MessageDeleted {
        id: String,
    },
    MessagePinned {
        id: Option<String>,
    },
    MessageUnpinned,
    CommunityState(CommunityState),
    /// Any other `type`: the reducer's switch does nothing.
    Other,
}

/// A frame as `applyEvent` sees it: the event and its top-level
/// `roomSlug` (the cross-room filter's, `"roomSlug" in ev`).
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// `Some` when the frame has a `roomSlug` key (its value as is).
    pub room_slug: Option<Value>,
    pub event: ChatEvent,
}

impl Frame {
    /// `"roomSlug" in ev && ev.roomSlug !== slug` is false.
    pub fn applies_to(&self, slug: &str) -> bool {
        match &self.room_slug {
            None => true,
            Some(Value::String(s)) => s == slug,
            Some(_) => false,
        }
    }
}

/// A string id (`ev.id`, `ev.pinnedMessageId`): what `===` against a
/// message's string id can match.
fn id_of(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

/// `JSON.parse(msg.data)` and the reducer's reading of it; `None` where the
/// TS's `try` swallows it (bad JSON, or `"roomSlug" in` a non-object).
pub fn parse_frame(data: &str) -> Option<Frame> {
    let v = js::json_parse(data).ok()?;
    let m = v.as_object()?;
    let room_slug = m.get("roomSlug").cloned();
    let event = match m.get("type").and_then(Value::as_str) {
        Some("replay") => ChatEvent::Replay {
            messages: messages_of(m.get("messages")),
            pinned: id_of(m.get("pinnedMessageId")),
        },
        Some("room_replaced") => ChatEvent::RoomReplaced {
            messages: messages_of(m.get("messages")),
            pinned: id_of(m.get("pinnedMessageId")),
        },
        // `ev.message.id` of undefined throws: swallowed.
        Some("message") => ChatEvent::Message(m.get("message").and_then(message_of)?),
        Some("message_deleted") => ChatEvent::MessageDeleted {
            id: id_of(m.get("id")).unwrap_or_default(),
        },
        Some("message_pinned") => ChatEvent::MessagePinned {
            id: id_of(m.get("id")),
        },
        Some("message_unpinned") => ChatEvent::MessageUnpinned,
        Some("community_state") => ChatEvent::CommunityState(CommunityState {
            enabled: m.get("enabled").is_some_and(js::truthy),
            reason: m
                .get("reason")
                .filter(|r| js::truthy(r))
                .map(|r| js::to_string(Some(r))),
        }),
        _ => ChatEvent::Other,
    };
    Some(Frame { room_slug, event })
}

/// `isValidNick` (community.ts:208): trimmed, `^[A-Za-z0-9_-]{1,20}$`, and
/// not a reserved name in any case.
pub fn is_valid_nick(nick: &str) -> bool {
    let t = js::trim(nick);
    let ok = (1..=20).contains(&t.len())
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    ok && !RESERVED_NICKS.contains(&t.to_ascii_lowercase().as_str())
}

/// The nickname input's `onChange` (NicknameModal.tsx:55): every run of
/// whitespace (`\s+`) becomes one `-`, then `maxLength` (20 UTF-16 units).
pub fn rewrite_nick_input(s: &str) -> String {
    let mut out = String::new();
    let mut in_ws = false;
    for c in s.chars() {
        if js::is_whitespace(c) {
            if !in_ws {
                out.push('-');
            }
            in_ws = true;
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    utf16_prefix(&out, NICK_MAX_LEN).to_owned()
}

/// `value.length` (UTF-16 code units).
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The longest prefix of `s` that's at most `units` UTF-16 code units
/// (an input's `maxLength`; a pair isn't split).
pub fn utf16_prefix(s: &str, units: usize) -> &str {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if n > units {
            return &s[..i];
        }
    }
    s
}

/// `mergeReplayMessages(prev, incoming)`: `incoming` when `prev` is empty;
/// else by id, the server's row winning, `prev`-only rows kept, sorted by
/// `createdAt` then id.
pub fn merge_replay_messages(prev: &[Message], incoming: &[Message]) -> Vec<Message> {
    if prev.is_empty() {
        return incoming.to_vec();
    }
    let mut by_id: indexmap::IndexMap<&str, &Message> = indexmap::IndexMap::new();
    for m in incoming {
        by_id.insert(&m.id, m);
    }
    for m in prev {
        by_id.entry(&m.id).or_insert(m);
    }
    let mut out: Vec<Message> = by_id.into_values().cloned().collect();
    // `a.createdAt - b.createdAt`, then the id. A missing `createdAt` (NaN,
    // which the TS comparator makes inconsistent) sorts last here, so the
    // order stays a total one.
    out.sort_by(|a, b| {
        let key = |m: &Message| {
            if m.created_at.is_nan() {
                f64::INFINITY
            } else {
                m.created_at
            }
        };
        key(a)
            .total_cmp(&key(b))
            .then_with(|| js_str_cmp(&a.id, &b.id))
    });
    out
}

/// `a < b` on JS strings (UTF-16 code units).
pub fn js_str_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// A piece of a linkified body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Text(String),
    Url(String),
}

/// JS `\w` (ASCII word characters), for `\b`.
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `TRAILING_PUNCT` (linkify-urls.ts:31).
fn is_trailing_punct(c: char) -> bool {
    ")].,!?;:'\"`>".contains(c)
}

/// `trimTrailingPunct`: the URL and what was stripped off its end.
fn trim_trailing_punct(url: &str) -> (&str, &str) {
    let mut end = url.len();
    while let Some(last) = url[..end].chars().next_back() {
        if !is_trailing_punct(last) {
            break;
        }
        if last == ')' {
            let u = &url[..end];
            let opens = u.matches('(').count();
            let closes = u.matches(')').count();
            if opens >= closes {
                break;
            }
        }
        end -= last.len_utf8();
    }
    (&url[..end], &url[end..])
}

/// `linkifyUrls(body)`: `/\bhttps?:\/\/[^\s<>]+/g` matches as anchors,
/// ended at the port when CJK text follows it (CC 2.1.353,
/// `urlEndBeforeCjkAfterPort`), their trailing sentence punctuation back
/// into the text, adjacent text merged.
pub fn linkify_urls(body: &str) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    if body.is_empty() {
        return segments;
    }
    fn push_text(segments: &mut Vec<Segment>, value: &str) {
        if value.is_empty() {
            return;
        }
        if let Some(Segment::Text(last)) = segments.last_mut() {
            last.push_str(value);
            return;
        }
        segments.push(Segment::Text(value.to_owned()));
    }
    let mut last_index = 0;
    let mut i = 0;
    while i < body.len() {
        let rest = &body[i..];
        let scheme = if rest.starts_with("https://") {
            8
        } else if rest.starts_with("http://") {
            7
        } else {
            0
        };
        // `\b` before the `h`: the previous character isn't a word one.
        let boundary = body[..i].chars().next_back().is_none_or(|p| !is_word(p));
        if scheme == 0 || !boundary {
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let tail = &rest[scheme..];
        let run = tail
            .char_indices()
            .find(|(_, c)| js::is_whitespace(*c) || *c == '<' || *c == '>')
            .map_or(tail.len(), |(j, _)| j);
        if run == 0 {
            // `[^\s<>]+` needs one character: no match here.
            i += scheme;
            continue;
        }
        let mut raw = &rest[..scheme + run];
        // CC 2.1.353: CJK text glued to the port isn't part of the URL; the
        // match ends there and the scan resumes right after the port.
        if let Some(end) =
            gpui_kit::base::text::url_end_before_cjk_after_port(raw).filter(|end| *end < raw.len())
        {
            raw = &raw[..end];
        }
        let (url, trailing) = trim_trailing_punct(raw);
        if url.is_empty() {
            i += raw.len();
            continue;
        }
        if i > last_index {
            push_text(&mut segments, &body[last_index..i]);
        }
        segments.push(Segment::Url(url.to_owned()));
        last_index = i + url.len();
        if !trailing.is_empty() {
            push_text(&mut segments, trailing);
            last_index += trailing.len();
        }
        i += raw.len();
    }
    if last_index < body.len() {
        push_text(&mut segments, &body[last_index..]);
    }
    segments
}

/// `formatTime(ts)` (Message.tsx:178) at `now`: `now` under a minute, `Nm`
/// under an hour, `Nh` under a day, else `toLocaleString(undefined, {month:
/// "short", day: "numeric", hour: "2-digit", minute: "2-digit"})` in en-US
/// (`Dec 6, 04:05 PM`).
pub fn format_time<Tz: TimeZone>(now: f64, ts: f64, tz: &Tz) -> String {
    let delta = now - ts;
    if delta < 60_000. {
        return "now".into();
    }
    if delta < 3_600_000. {
        return format!("{}m", (delta / 60_000.).floor());
    }
    if delta < 86_400_000. {
        return format!("{}h", (delta / 3_600_000.).floor());
    }
    let Some(d) = at(tz, ts) else {
        return "Invalid Date".into();
    };
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (pm, h) = d.hour12();
    format!(
        "{} {}, {h:02}:{:02} {}",
        MONTHS[d.month0() as usize],
        d.day(),
        d.minute(),
        if pm { "PM" } else { "AM" }
    )
}

fn at<Tz: TimeZone>(tz: &Tz, ms: f64) -> Option<DateTime<Tz>> {
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return None;
    }
    tz.timestamp_millis_opt(ms.floor() as i64).single()
}

static MEMBER_COLLATOR: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| {
    Collator::try_new(CollatorPreferences::default(), CollatorOptions::default())
        .expect("the root collation data is compiled in")
});

/// MembersList.tsx:38: own nick first (case-insensitive), then
/// `toLowerCase()` names by `localeCompare` (ICU root collation with default
/// tertiary strength).
pub fn sort_members(members: &[String], my_nick: Option<&str>) -> Vec<String> {
    let my = my_nick.map(str::to_lowercase);
    let mut out = members.to_vec();
    out.sort_by(|a, b| {
        let (al, bl) = (a.to_lowercase(), b.to_lowercase());
        if let Some(my) = &my {
            if &al == my && &bl != my {
                return Ordering::Less;
            }
            if &bl == my && &al != my {
                return Ordering::Greater;
            }
        }
        MEMBER_COLLATOR.compare(&al, &bl)
    });
    out
}

/// What `/api/community/prefs` answers, as the hooks read it: `consent`
/// `"yes"` / `"no"` (else none) and a non-empty string `nick`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefs {
    pub consent: Option<Consent>,
    pub nick: Option<String>,
}

/// The opt-in (`CommunityConsent` without its `null`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consent {
    Yes,
    No,
}

impl Consent {
    pub fn as_str(self) -> &'static str {
        match self {
            Consent::Yes => "yes",
            Consent::No => "no",
        }
    }

    /// `raw === "yes" || raw === "no" ? raw : null`.
    pub fn parse(raw: Option<&str>) -> Option<Consent> {
        match raw {
            Some("yes") => Some(Consent::Yes),
            Some("no") => Some(Consent::No),
            _ => None,
        }
    }
}

/// The prefs answer's body as both hooks read it.
pub fn prefs_of(v: &Value) -> Prefs {
    Prefs {
        consent: Consent::parse(v.get("consent").and_then(Value::as_str)),
        nick: v
            .get("nick")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_prefix_keeps_pairs_whole() {
        assert_eq!(utf16_prefix("ab\u{1F600}c", 3), "ab");
        assert_eq!(utf16_prefix("ab\u{1F600}c", 4), "ab\u{1F600}");
        assert_eq!(utf16_prefix("abc", 5), "abc");
    }
}
