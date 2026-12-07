//! The AdminPanel (U16d) as a pure model: `components/community/AdminPanel.tsx`
//! over `use-community.ts`'s admin calls (`adminCall`, :667-850), every one
//! through the app's `/api/community/admin/[...path]` proxy.
//!
//! The panel is mounted while the shield is on and the install is an admin
//! (`adminOpen && community.isAdmin`, CommunityChat.tsx:507): [`Chat::panel`].
//! Its sections, in the TS's order: the kill switch, "Post as admin", "Open
//! channel", "Room ops" (clear, compact), "Members", "Bans", "Banned words".
//! Each action returns the [`Req::Panel`]s the host sends, and each answer
//! comes back as a [`Reply::Panel`]. The three confirms (disable, clear,
//! compact) are page [`Dialog`]s.
//!
//! The lists' refresh follows the TS's effects: the bans, the banned words
//! and the members are fetched on mount, after the action that changes them
//! (the `*Trigger` counters), the members again when the "Post as admin"
//! room changes, and all three whenever the hook's value changes (the
//! effects depend on the whole `community` object, whose identity follows
//! every piece of the hook's state: a message, the connection, each 15 s
//! presence answer). [`CommunityPage::panel_effects`] works that out after
//! each change, as React re-renders.

use claudius_agent::js;
use serde_json::{Map, Value, json};

use crate::page::{Chat, CommunityPage, Dialog, Req};
use crate::types::{CommunityState, Message, Room, utf16_prefix};

/// `maxLength` of the kill switch's reason (AdminPanel.tsx:386).
pub const KILL_REASON_MAX: usize = 200;
/// `maxLength` of the banned-word field (AdminPanel.tsx:774).
pub const WORD_MAX: usize = 100;
/// The compact keep-count's bounds and default (AdminPanel.tsx:104, :534).
pub const KEEP_MAX: f64 = 10_000.;
pub const KEEP_DEFAULT: f64 = 100.;

/// `confirm()` of the kill switch (AdminPanel.tsx:250).
pub const DISABLE_CONFIRM: &str = "Disable the community for ALL connected users? They'll see an offline overlay until you re-enable.";
/// `channelSlugError` (AdminPanel.tsx:344).
pub const SLUG_ERROR: &str =
    "slug must be lowercase, start with a letter or digit, only [a-z0-9_-]";

/// An admin call's answer as `adminCall` returns it (use-community.ts:667).
#[derive(Clone, Debug, PartialEq)]
pub enum AdminAnswer {
    /// `{ ok: true, data: j }`: `j` is the body's JSON, `{}` when it isn't.
    Ok(Value),
    /// `{ ok: false, error: j.error ?? \`HTTP ${r.status}\` }`.
    Failed(String),
    /// The fetch rejected: the handler's `await` throws where it stands.
    Rejected,
}

/// `BanKind`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BanKind {
    #[default]
    Nick,
    Ip,
}

impl BanKind {
    pub const ALL: [BanKind; 2] = [BanKind::Nick, BanKind::Ip];

    pub fn as_str(self) -> &'static str {
        match self {
            BanKind::Nick => "nick",
            BanKind::Ip => "ip",
        }
    }

    /// The value field's placeholder (AdminPanel.tsx:668).
    pub fn placeholder(self) -> &'static str {
        match self {
            BanKind::Nick => "alice",
            BanKind::Ip => "1.2.3.4",
        }
    }
}

/// `Ban` (lib/shared/community.ts:33), as the list draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ban {
    /// `` `${b.id}` `` (the key and the DELETE's path).
    pub id: String,
    pub kind: String,
    pub value: String,
    /// The reason when truthy (`{b.reason && ...}`).
    pub reason: Option<String>,
}

/// `BannedWord`.
#[derive(Clone, Debug, PartialEq)]
pub struct BannedWord {
    pub word: String,
}

/// `ChannelMember` (lib/shared/community.ts:67).
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelMember {
    pub nick: String,
    pub online: bool,
    /// `messageCount` as sent (a number, normally).
    pub message_count: Value,
    pub first_seen: Option<f64>,
    pub last_seen: Option<f64>,
}

impl ChannelMember {
    /// `m.messageCount === 0`: connected, never posted.
    pub fn is_lurker(&self) -> bool {
        self.message_count.as_f64() == Some(0.)
    }
}

/// A string field as React renders it: a string, a number's text, else
/// nothing.
fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(_)) | Some(Value::Bool(_)) => js::to_string(v),
        _ => String::new(),
    }
}

fn items<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// `data?.bans ?? []`.
pub fn bans_of(data: &Value) -> Vec<Ban> {
    items(data, "bans")
        .iter()
        .map(|b| Ban {
            id: js::to_string(b.get("id")),
            kind: text_of(b.get("kind")),
            value: text_of(b.get("value")),
            reason: b
                .get("reason")
                .filter(|r| js::truthy(r))
                .map(|r| text_of(Some(r))),
        })
        .collect()
}

/// `data?.words ?? []`.
pub fn words_of(data: &Value) -> Vec<BannedWord> {
    items(data, "words")
        .iter()
        .map(|w| BannedWord {
            word: text_of(w.get("word")),
        })
        .collect()
}

/// `data?.members ?? []`.
pub fn members_of(data: &Value) -> Vec<ChannelMember> {
    items(data, "members")
        .iter()
        .map(|m| ChannelMember {
            nick: text_of(m.get("nick")),
            online: m.get("online").is_some_and(js::truthy),
            message_count: m.get("messageCount").cloned().unwrap_or(Value::Null),
            first_seen: m.get("firstSeen").and_then(Value::as_f64),
            last_seen: m.get("lastSeen").and_then(Value::as_f64),
        })
        .collect()
}

/// `SLUG_RE.test(slug)`: `/^[a-z0-9][a-z0-9_-]{0,30}$/`.
pub fn slug_valid(slug: &str) -> bool {
    let b = slug.as_bytes();
    let first = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    !b.is_empty()
        && b.len() <= 31
        && first(b[0])
        && b[1..].iter().all(|&c| first(c) || c == b'_' || c == b'-')
}

/// The slug field's `onChange`: `value.toLowerCase().replace(/\s+/g, "-")`.
pub fn slug_input(value: &str) -> String {
    let mut out = String::new();
    let mut in_space = false;
    for c in value.to_lowercase().chars() {
        if js::is_whitespace(c) {
            if !in_space {
                out.push('-');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// The keep field's `onChange`: `Math.max(0, Math.min(10000,
/// Number(value) || 0))`.
pub fn keep_input(value: &str) -> f64 {
    let n = js::to_number(value);
    let n = if n.is_nan() || n == 0. { 0. } else { n };
    n.clamp(0., KEEP_MAX)
}

/// `currentRoomName(rooms, slug)` (AdminPanel.tsx:812).
pub fn room_name(rooms: &[Room], slug: &str) -> String {
    rooms
        .iter()
        .find(|r| r.slug == slug)
        .and_then(|r| r.name.clone())
        .unwrap_or_else(|| format!("#{slug}"))
}

/// `formatRelative(ts)` at `now` (AdminPanel.tsx:823): `now`, `Nm`, `Nh`,
/// `Nd`.
pub fn format_relative(now: f64, ts: f64) -> String {
    let delta = now - ts;
    if delta < 60_000. {
        return "now".into();
    }
    if delta < 3_600_000. {
        return format!("{}m", js::number_to_string((delta / 60_000.).floor()));
    }
    if delta < 86_400_000. {
        return format!("{}h", js::number_to_string((delta / 3_600_000.).floor()));
    }
    format!("{}d", js::number_to_string((delta / 86_400_000.).floor()))
}

/// `new Date(ms).toLocaleString()` in en-US (`12/6/2026, 11:10:36 PM`).
pub fn locale_string<Tz: chrono::TimeZone>(ms: f64, tz: &Tz) -> String {
    use chrono::{Datelike as _, Timelike as _};
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return "Invalid Date".into();
    }
    let Some(d) = tz.timestamp_millis_opt(ms.floor() as i64).single() else {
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

/// A member row's stats label (AdminPanel.tsx:620).
pub fn stats_label(m: &ChannelMember, now: f64) -> String {
    if m.is_lurker() {
        return "connected · no posts".into();
    }
    let seen = match m.last_seen {
        Some(t) => format_relative(now, t),
        None => "\u{2014}".into(),
    };
    format!("{}·{seen}", js::to_string(Some(&m.message_count)))
}

/// A member row's stats tooltip (AdminPanel.tsx:623).
pub fn stats_title<Tz: chrono::TimeZone>(m: &ChannelMember, room: &str, tz: &Tz) -> String {
    if m.is_lurker() {
        return format!("Connected to #{room} \u{2014} has not posted yet");
    }
    let n = js::to_string(Some(&m.message_count));
    let s = if m.message_count.as_f64() == Some(1.) {
        ""
    } else {
        "s"
    };
    let first = m
        .first_seen
        .map(|f| format!(" · first seen {}", locale_string(f, tz)))
        .unwrap_or_default();
    format!(
        "{n} message{s} · last seen {}{first}",
        locale_string(m.last_seen.unwrap_or(0.), tz)
    )
}

/// The note after a ban (AdminPanel.tsx:700): `purgedCount === 0` (strict:
/// only the number zero) or the count.
pub fn purged_note(purged: &Value) -> String {
    match purged.as_f64() {
        Some(0.) => "Ban added. No prior messages to purge.".into(),
        _ => {
            let s = if purged.as_f64() == Some(1.) { "" } else { "s" };
            format!(
                "Ban added; purged {} previous message{s}.",
                js::to_string(Some(purged))
            )
        }
    }
}

/// The disabled state's note (AdminPanel.tsx:406).
pub fn disabled_note(state: &CommunityState) -> String {
    let reason = match &state.reason {
        Some(r) => format!("Reason: \"{r}\"."),
        None => "No reason set.".into(),
    };
    format!("Disabled. {reason} Users are blocked from posting and see an offline overlay.")
}

/// The panel's text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    KillReason,
    AnnounceBody,
    Slug,
    Name,
    Desc,
    Keep,
    BanValue,
    BanReason,
    Word,
}

impl Field {
    pub const ALL: [Field; 9] = [
        Field::KillReason,
        Field::AnnounceBody,
        Field::Slug,
        Field::Name,
        Field::Desc,
        Field::Keep,
        Field::BanValue,
        Field::BanReason,
        Field::Word,
    ];

    /// The field's test selector.
    pub fn id(self) -> &'static str {
        match self {
            Field::KillReason => "community-admin-kill-reason",
            Field::AnnounceBody => "community-admin-announce-body",
            Field::Slug => "community-admin-channel-slug",
            Field::Name => "community-admin-channel-name",
            Field::Desc => "community-admin-channel-desc",
            Field::Keep => "community-admin-compact-keep",
            Field::BanValue => "community-admin-ban-value",
            Field::BanReason => "community-admin-ban-reason",
            Field::Word => "community-admin-word",
        }
    }

    /// The placeholder (the ban value's follows the kind).
    pub fn placeholder(self, kind: BanKind) -> &'static str {
        match self {
            Field::KillReason => "reason shown to users (optional)",
            Field::AnnounceBody => "Announcement\u{2026}",
            Field::Slug => "slug (e.g. announcements)",
            Field::Name => "display name (e.g. #announcements)",
            Field::Desc => "description (optional)",
            Field::Keep => "",
            Field::BanValue => kind.placeholder(),
            Field::BanReason => "reason (optional)",
            Field::Word => "word or phrase",
        }
    }

    /// `font-mono`.
    pub fn mono(self) -> bool {
        matches!(
            self,
            Field::Slug | Field::Keep | Field::BanValue | Field::Word
        )
    }
}

/// Which room op is running (`roomOpBusy`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomOp {
    Clear,
    Compact,
}

/// What an admin call in flight was for.
#[derive(Clone, Debug, PartialEq)]
enum Op {
    ListBans,
    ListWords,
    ListMembers,
    Announce,
    Ban,
    Unban,
    Disable,
    Enable,
    AddWord,
    RemoveWord,
    CreateRoom,
    Room,
}

/// The hook's value, as far as the panel's effects see it change (the
/// `community` object's dependencies, compared by content; each presence
/// answer counts as a change, a new array each time).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HookValue {
    configured: bool,
    nick: Option<String>,
    is_admin: bool,
    rooms: Vec<Room>,
    rooms_error: Option<String>,
    current_room: String,
    messages: Vec<Message>,
    pinned_id: Option<String>,
    connected: bool,
    has_more: bool,
    loading_older: bool,
    members: Vec<String>,
    presence_answers: u64,
    community_state: CommunityState,
}

impl HookValue {
    pub(crate) fn of(c: &Chat, nick: Option<&str>) -> HookValue {
        HookValue {
            configured: c.configured,
            nick: nick.map(str::to_owned),
            is_admin: c.is_admin,
            rooms: c.rooms.clone(),
            rooms_error: c.rooms_error.clone(),
            current_room: c.current_room.clone(),
            messages: c.messages.clone(),
            pinned_id: c.pinned_id.clone(),
            connected: c.connected,
            has_more: c.has_more,
            loading_older: c.loading_older,
            members: c.members.clone(),
            presence_answers: c.presence_answers,
            community_state: c.community_state.clone(),
        }
    }
}

/// The panel's state (AdminPanel.tsx:57-122).
#[derive(Clone, Debug, PartialEq)]
pub struct AdminPanel {
    /// Which mount this is (the view's fields belong to one).
    pub instance: u64,
    pub announce_room: String,
    pub announce_body: String,
    pub announce_busy: bool,
    pub announce_err: Option<String>,
    pub bans: Option<Vec<Ban>>,
    pub ban_kind: BanKind,
    pub ban_value: String,
    pub ban_reason: String,
    pub ban_purge: bool,
    pub ban_busy: bool,
    pub ban_err: Option<String>,
    /// `banLastPurged` (`data?.purgedCount ?? 0`).
    pub ban_last_purged: Option<Value>,
    pub kill_reason: String,
    pub kill_busy: bool,
    pub kill_err: Option<String>,
    pub words: Option<Vec<BannedWord>>,
    pub word_input: String,
    pub word_busy: bool,
    pub word_err: Option<String>,
    pub channel_slug: String,
    pub channel_name: String,
    pub channel_desc: String,
    pub channel_busy: bool,
    pub channel_err: Option<String>,
    pub compact_keep: f64,
    pub room_op_busy: Option<RoomOp>,
    pub room_op_err: Option<String>,
    pub members: Option<Vec<ChannelMember>>,
    pub members_busy: bool,
    calls: Vec<(u64, Op)>,
    /// The fetch each list takes the answer of (an effect's `cancelled`).
    bans_fetch: u64,
    words_fetch: u64,
    members_fetch: u64,
    seen: Option<HookValue>,
}

fn next(t: &mut u64) -> u64 {
    *t += 1;
    *t
}

/// `body.trim() || undefined`.
fn opt_trim(s: &str) -> Option<String> {
    let t = js::trim(s);
    (!t.is_empty()).then(|| t.to_owned())
}

impl AdminPanel {
    fn new(instance: u64, room: &str) -> AdminPanel {
        AdminPanel {
            instance,
            announce_room: room.to_owned(),
            announce_body: String::new(),
            announce_busy: false,
            announce_err: None,
            bans: None,
            ban_kind: BanKind::Nick,
            ban_value: String::new(),
            ban_reason: String::new(),
            ban_purge: true,
            ban_busy: false,
            ban_err: None,
            ban_last_purged: None,
            kill_reason: String::new(),
            kill_busy: false,
            kill_err: None,
            words: None,
            word_input: String::new(),
            word_busy: false,
            word_err: None,
            channel_slug: String::new(),
            channel_name: String::new(),
            channel_desc: String::new(),
            channel_busy: false,
            channel_err: None,
            compact_keep: KEEP_DEFAULT,
            room_op_busy: None,
            room_op_err: None,
            members: None,
            members_busy: false,
            calls: Vec::new(),
            bans_fetch: 0,
            words_fetch: 0,
            members_fetch: 0,
            seen: None,
        }
    }

    /// A field's text as the view shows it (the controlled `value`).
    pub fn value(&self, f: Field) -> String {
        match f {
            Field::KillReason => self.kill_reason.clone(),
            Field::AnnounceBody => self.announce_body.clone(),
            Field::Slug => self.channel_slug.clone(),
            Field::Name => self.channel_name.clone(),
            Field::Desc => self.channel_desc.clone(),
            Field::Keep => js::number_to_string(self.compact_keep),
            Field::BanValue => self.ban_value.clone(),
            Field::BanReason => self.ban_reason.clone(),
            Field::Word => self.word_input.clone(),
        }
    }

    /// A field's `onChange` (with the inputs' `maxLength`).
    pub fn set(&mut self, f: Field, text: &str) {
        match f {
            Field::KillReason => self.kill_reason = utf16_prefix(text, KILL_REASON_MAX).to_owned(),
            Field::AnnounceBody => self.announce_body = text.to_owned(),
            Field::Slug => self.channel_slug = slug_input(text),
            Field::Name => self.channel_name = text.to_owned(),
            Field::Desc => self.channel_desc = text.to_owned(),
            Field::Keep => self.compact_keep = keep_input(text),
            Field::BanValue => self.ban_value = text.to_owned(),
            Field::BanReason => self.ban_reason = text.to_owned(),
            Field::Word => self.word_input = utf16_prefix(text, WORD_MAX).to_owned(),
        }
    }

    /// `SLUG_RE.test(channelSlug.trim())`.
    pub fn slug_valid(&self) -> bool {
        slug_valid(js::trim(&self.channel_slug))
    }

    /// `channelSlugError`.
    pub fn slug_error(&self) -> Option<&'static str> {
        (!self.channel_slug.is_empty() && !self.slug_valid()).then_some(SLUG_ERROR)
    }

    /// The buttons' `disabled` (the panel only shows to an admin, so
    /// `!community.isAdmin` is always false here).
    pub fn announce_disabled(&self) -> bool {
        self.announce_busy || js::trim(&self.announce_body).is_empty()
    }

    pub fn channel_disabled(&self) -> bool {
        self.channel_busy || !self.slug_valid() || js::trim(&self.channel_name).is_empty()
    }

    pub fn ban_disabled(&self) -> bool {
        self.ban_busy || js::trim(&self.ban_value).is_empty()
    }

    pub fn word_disabled(&self) -> bool {
        self.word_busy || js::trim(&self.word_input).is_empty()
    }

    /// The purge note under the ban form (`banLastPurged !== null &&
    /// !banErr`).
    pub fn purged_note(&self) -> Option<String> {
        match (&self.ban_last_purged, &self.ban_err) {
            (Some(p), None) => Some(purged_note(p)),
            _ => None,
        }
    }

    fn call(
        &mut self,
        t: &mut u64,
        op: Op,
        method: &'static str,
        path: String,
        body: Option<Value>,
    ) -> Req {
        let ticket = next(t);
        self.calls.push((ticket, op));
        Req::Panel {
            ticket,
            method,
            path,
            body,
        }
    }

    fn fetch_bans(&mut self, t: &mut u64) -> Req {
        let r = self.call(t, Op::ListBans, "GET", "/bans".into(), None);
        self.bans_fetch = *t;
        r
    }

    fn fetch_words(&mut self, t: &mut u64) -> Req {
        let r = self.call(t, Op::ListWords, "GET", "/banned-words".into(), None);
        self.words_fetch = *t;
        r
    }

    fn fetch_members(&mut self, t: &mut u64) -> Req {
        // `setMembersBusy(true)` before the fetch.
        self.members_busy = true;
        let path = format!(
            "/rooms/{}/members",
            crate::page::encode(&self.announce_room)
        );
        let r = self.call(t, Op::ListMembers, "GET", path, None);
        self.members_fetch = *t;
        r
    }

    /// The three effects, in their order.
    fn fetch_all(&mut self, t: &mut u64) -> Vec<Req> {
        vec![
            self.fetch_bans(t),
            self.fetch_words(t),
            self.fetch_members(t),
        ]
    }
}

impl CommunityPage {
    fn panel_parts(&mut self) -> Option<(&mut AdminPanel, &mut u64)> {
        let tickets = &mut self.tickets;
        let panel = self.chat.as_mut()?.panel.as_mut()?;
        Some((panel, tickets))
    }

    /// The panel's effects after a change: it mounts while the shield is
    /// on for an admin (fetching its three lists), unmounts otherwise, and
    /// fetches the three again when the hook's value changed.
    pub fn panel_effects(&mut self) -> Vec<Req> {
        let nick = self.nick().map(str::to_owned);
        let instance = self.tickets + 1;
        let Some(c) = self.chat.as_mut() else {
            return Vec::new();
        };
        let want = c.admin_open && c.is_admin;
        match (want, c.panel.is_some()) {
            (false, true) => {
                c.panel = None;
                return Vec::new();
            }
            (false, false) => return Vec::new(),
            (true, false) => {
                self.tickets = instance;
                c.panel = Some(AdminPanel::new(instance, &c.current_room));
            }
            (true, true) => {}
        }
        let now = HookValue::of(c, nick.as_deref());
        let Some(panel) = c.panel.as_mut() else {
            return Vec::new();
        };
        if panel.seen.as_ref() == Some(&now) {
            return Vec::new();
        }
        panel.seen = Some(now);
        panel.fetch_all(&mut self.tickets)
    }

    /// The panel's X: `onClose` (`setAdminOpen(false)`).
    pub fn panel_close(&mut self) -> Vec<Req> {
        if let Some(c) = self.chat.as_mut() {
            c.admin_open = false;
        }
        self.panel_effects()
    }

    /// A field typed into.
    pub fn panel_type(&mut self, f: Field, text: &str) {
        if let Some((p, _)) = self.panel_parts() {
            p.set(f, text);
        }
    }

    /// The "Post as admin" select (`setAnnounceRoom`): the members follow.
    pub fn panel_pick_room(&mut self, slug: &str) -> Vec<Req> {
        let Some((p, t)) = self.panel_parts() else {
            return Vec::new();
        };
        if p.announce_room == slug {
            return Vec::new();
        }
        p.announce_room = slug.to_owned();
        vec![p.fetch_members(t)]
    }

    /// The ban kind select.
    pub fn panel_ban_kind(&mut self, kind: BanKind) {
        if let Some((p, _)) = self.panel_parts() {
            p.ban_kind = kind;
        }
    }

    /// The purge checkbox.
    pub fn panel_toggle_purge(&mut self) {
        if let Some((p, _)) = self.panel_parts() {
            p.ban_purge = !p.ban_purge;
        }
    }

    /// The members' refresh button (`refreshMembers`).
    pub fn panel_refresh_members(&mut self) -> Vec<Req> {
        match self.panel_parts() {
            Some((p, t)) if !p.members_busy => vec![p.fetch_members(t)],
            _ => Vec::new(),
        }
    }

    /// "Send announcement" (`announce`).
    pub fn panel_announce(&mut self) -> Vec<Req> {
        let Some((p, t)) = self.panel_parts() else {
            return Vec::new();
        };
        let Some(body) = opt_trim(&p.announce_body) else {
            return Vec::new();
        };
        p.announce_busy = true;
        p.announce_err = None;
        let room = p.announce_room.clone();
        let body = json!({ "roomSlug": room, "body": body });
        vec![p.call(t, Op::Announce, "POST", "/messages".into(), Some(body))]
    }

    /// "Add ban" (`createBan`).
    pub fn panel_add_ban(&mut self) -> Vec<Req> {
        let Some((p, t)) = self.panel_parts() else {
            return Vec::new();
        };
        let Some(value) = opt_trim(&p.ban_value) else {
            return Vec::new();
        };
        p.ban_busy = true;
        p.ban_err = None;
        p.ban_last_purged = None;
        // `reason: undefined` drops out of the JSON.
        let mut body = Map::new();
        body.insert("kind".into(), json!(p.ban_kind.as_str()));
        body.insert("value".into(), json!(value));
        if let Some(r) = opt_trim(&p.ban_reason) {
            body.insert("reason".into(), json!(r));
        }
        body.insert("purgeMessages".into(), json!(p.ban_purge));
        vec![p.call(
            t,
            Op::Ban,
            "POST",
            "/bans".into(),
            Some(Value::Object(body)),
        )]
    }

    /// A ban's trash button (`liftBan`).
    pub fn panel_lift_ban(&mut self, id: &str) -> Vec<Req> {
        let Some((p, t)) = self.panel_parts() else {
            return Vec::new();
        };
        vec![p.call(t, Op::Unban, "DELETE", format!("/bans/{id}"), None)]
    }

    /// The kill switch: its confirm first.
    pub fn panel_ask_disable(&mut self) {
        if let Some(c) = self.chat.as_mut()
            && c.panel.is_some()
        {
            c.dialog = Some(Dialog::Disable);
        }
    }

    /// "Re-enable community" (`enable`, no confirm).
    pub fn panel_enable(&mut self) -> Vec<Req> {
        let Some((p, t)) = self.panel_parts() else {
            return Vec::new();
        };
        p.kill_busy = true;
        p.kill_err = None;
        vec![p.call(t, Op::Enable, "POST", "/community/enable".into(), None)]
    }

    /// The banned-word "+" or Enter (`addWord`).
    pub fn panel_add_word(&mut self) -> Vec<Req> {
        let Some((p, t)) = self.panel_parts() else {
            return Vec::new();
        };
        let Some(word) = opt_trim(&p.word_input) else {
            return Vec::new();
        };
        p.word_busy = true;
        p.word_err = None;
        let body = json!({ "word": word });
        vec![p.call(t, Op::AddWord, "POST", "/banned-words".into(), Some(body))]
    }

    /// Enter in the banned-word field: `if (!bannedWordBusy) addWord()`.
    pub fn panel_word_enter(&mut self) -> Vec<Req> {
        let idle = self.panel_parts().is_some_and(|(p, _)| !p.word_busy);
        if idle {
            self.panel_add_word()
        } else {
            Vec::new()
        }
    }

    /// A banned word's trash button (`removeWord`).
    pub fn panel_remove_word(&mut self, word: &str) -> Vec<Req> {
        let Some((p, t)) = self.panel_parts() else {
            return Vec::new();
        };
        let path = format!("/banned-words/{}", crate::page::encode(word));
        vec![p.call(t, Op::RemoveWord, "DELETE", path, None)]
    }

    /// "Open channel" (`createChannel`).
    pub fn panel_create_channel(&mut self) -> Vec<Req> {
        let Some((p, t)) = self.panel_parts() else {
            return Vec::new();
        };
        let (Some(slug), Some(name)) = (opt_trim(&p.channel_slug), opt_trim(&p.channel_name))
        else {
            return Vec::new();
        };
        p.channel_busy = true;
        p.channel_err = None;
        // `description: description ?? null`.
        let body = json!({
            "slug": slug,
            "name": name,
            "description": opt_trim(&p.channel_desc),
        });
        vec![p.call(t, Op::CreateRoom, "POST", "/rooms".into(), Some(body))]
    }

    /// "Clear all messages": its confirm first.
    pub fn panel_ask_clear(&mut self) {
        if let Some(c) = self.chat.as_mut()
            && let Some(p) = c.panel.as_ref()
        {
            c.dialog = Some(Dialog::Clear {
                room: p.announce_room.clone(),
            });
        }
    }

    /// "Compact": in range, then its confirm.
    pub fn panel_ask_compact(&mut self) {
        if let Some(c) = self.chat.as_mut()
            && let Some(p) = c.panel.as_ref()
        {
            if p.compact_keep < 0. || p.compact_keep > KEEP_MAX {
                return;
            }
            c.dialog = Some(Dialog::Compact {
                room: p.announce_room.clone(),
                keep: p.compact_keep,
            });
        }
    }

    /// A panel confirm answered OK.
    pub(crate) fn panel_confirmed(&mut self, d: Dialog) -> Vec<Req> {
        let Some((p, t)) = self.panel_parts() else {
            return Vec::new();
        };
        match d {
            Dialog::Disable => {
                p.kill_busy = true;
                p.kill_err = None;
                // `reason ? { reason } : undefined`.
                let body = opt_trim(&p.kill_reason).map(|r| json!({ "reason": r }));
                vec![p.call(t, Op::Disable, "POST", "/community/disable".into(), body)]
            }
            Dialog::Clear { room } => {
                p.room_op_busy = Some(RoomOp::Clear);
                p.room_op_err = None;
                let path = format!("/rooms/{}/clear", crate::page::encode(&room));
                vec![p.call(t, Op::Room, "POST", path, None)]
            }
            Dialog::Compact { room, keep } => {
                p.room_op_busy = Some(RoomOp::Compact);
                p.room_op_err = None;
                let path = format!(
                    "/rooms/{}/compact?keep={}",
                    crate::page::encode(&room),
                    crate::page::encode(&js::number_to_string(keep))
                );
                vec![p.call(t, Op::Room, "POST", path, None)]
            }
            _ => Vec::new(),
        }
    }

    /// An admin call's answer.
    pub(crate) fn panel_reply(&mut self, ticket: u64, r: AdminAnswer) -> Vec<Req> {
        let Some((p, t)) = self.panel_parts() else {
            return Vec::new();
        };
        let Some(i) = p.calls.iter().position(|(k, _)| *k == ticket) else {
            return Vec::new();
        };
        let (_, op) = p.calls.remove(i);
        // The fetch rejected: the handler stops at its `await` (a busy
        // flag stays on), a list keeps what it had.
        if r == AdminAnswer::Rejected {
            return Vec::new();
        }
        let ok = match &r {
            AdminAnswer::Ok(_) => Ok(()),
            AdminAnswer::Failed(e) => Err(e.clone()),
            AdminAnswer::Rejected => unreachable!(),
        };
        let data = match &r {
            AdminAnswer::Ok(d) => d.clone(),
            _ => Value::Null,
        };
        let mut out = Vec::new();
        let mut refresh_rooms = false;
        match op {
            Op::ListBans if ticket == p.bans_fetch => p.bans = Some(bans_of(&data)),
            Op::ListWords if ticket == p.words_fetch => p.words = Some(words_of(&data)),
            Op::ListMembers if ticket == p.members_fetch => {
                p.members = Some(members_of(&data));
                p.members_busy = false;
            }
            Op::ListBans | Op::ListWords | Op::ListMembers => {}
            Op::Announce => {
                p.announce_busy = false;
                match ok {
                    Ok(()) => p.announce_body.clear(),
                    Err(e) => p.announce_err = Some(e),
                }
            }
            Op::Ban => {
                p.ban_busy = false;
                match ok {
                    Ok(()) => {
                        p.ban_last_purged = Some(match data.get("purgedCount") {
                            None | Some(Value::Null) => json!(0),
                            Some(v) => v.clone(),
                        });
                        p.ban_value.clear();
                        p.ban_reason.clear();
                        out.push(p.fetch_bans(t));
                    }
                    Err(e) => p.ban_err = Some(e),
                }
            }
            Op::Unban => {
                if ok.is_ok() {
                    out.push(p.fetch_bans(t));
                }
            }
            Op::Disable => {
                p.kill_busy = false;
                match ok {
                    Ok(()) => p.kill_reason.clear(),
                    Err(e) => p.kill_err = Some(e),
                }
            }
            Op::Enable => {
                p.kill_busy = false;
                if let Err(e) = ok {
                    p.kill_err = Some(e);
                }
            }
            Op::AddWord => {
                p.word_busy = false;
                match ok {
                    Ok(()) => {
                        p.word_input.clear();
                        out.push(p.fetch_words(t));
                    }
                    Err(e) => p.word_err = Some(e),
                }
            }
            Op::RemoveWord => {
                if ok.is_ok() {
                    out.push(p.fetch_words(t));
                }
            }
            Op::CreateRoom => {
                // `createRoom` bumped the rooms' refetch first.
                refresh_rooms = ok.is_ok();
                p.channel_busy = false;
                match ok {
                    Ok(()) => {
                        p.channel_slug.clear();
                        p.channel_name.clear();
                        p.channel_desc.clear();
                    }
                    Err(e) => p.channel_err = Some(e),
                }
            }
            Op::Room => {
                p.room_op_busy = None;
                if let Err(e) = ok {
                    p.room_op_err = Some(e);
                }
            }
        }
        if refresh_rooms {
            out.extend(self.refresh_rooms());
        }
        out
    }
}
