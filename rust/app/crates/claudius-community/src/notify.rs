//! The community notifications (U16c) as a pure model:
//! `lib/client/use-community-notifications.ts`, the app-wide subscriber
//! `CommunityNotificationsProvider` mounts at the layout root.
//!
//! [`CommunityNotify`] holds the hook's state; every action returns the
//! [`NotifyReq`]s its host carries out, and every answer comes back as a
//! [`NotifyReply`]. As the page model ([`crate::page`]), the hook's effects
//! are worked out by [`CommunityNotify::effects`] after each change, from
//! their dependencies:
//!
//! - the rooms (:322): while the user has consented and the server URL is
//!   known (`configured`), `GET <server>/rooms` now and every 5 minutes;
//! - the fanout (:584): one stream per known room but the one in view,
//!   with `?nick=` once the nick is known, reopened whenever the rooms
//!   list (each answer is a new array), the room in view or the nick
//!   change;
//! - the DM stream (:712): `/dms/stream?for=<nick>` while configured and
//!   the nick is known.
//!
//! A channel message newer than its room's watermark (`handleNewMessage`)
//! always lands in the per-room message cache ([`CacheOp`]) and advances
//! the watermark; it counts as unread, and a live one is toasted
//! ([`NotifyToast`]), only when the bell is on and it's neither ours nor
//! in the room in view. A DM (`handleNewDm`) counts and toasts when it's
//! not ours, not from the peer in view, and the bell is on. What's
//! persisted: the bell (`LS_ENABLED`) and the watermarks
//! (`LS_LAST_SEEN_BY_ROOM`); the legacy single watermark is read once as
//! a floor and removed.
//!
//! The desktop app runs the hook in Electron, whose `Notification.permission`
//! is `"granted"`: the bell's toggle never prompts, and every toast the
//! hook builds is shown.

use std::collections::HashMap;

use claudius_agent::js;
use indexmap::IndexMap;
use serde_json::Value;

use crate::page::{RoomCache, StreamMsg};
use crate::types::{self, ChatEvent, Consent, Message, Prefs, Room};

/// `LS_ENABLED` (use-community-notifications.ts:71): `"1"` is on.
pub const LS_ENABLED: &str = "claudius.community.notifications.enabled";
/// `LS_LAST_SEEN_BY_ROOM` (:72): the per-room watermarks, as JSON.
pub const LS_LAST_SEEN_BY_ROOM: &str = "claudius.community.notifications.lastSeenByRoom";
/// `LS_LEGACY_LAST_SEEN` (:76): read once as a floor, then removed.
pub const LS_LEGACY_LAST_SEEN: &str = "claudius.community.notifications.lastSeen";
/// The rooms list's refetch interval (:339).
pub const ROOMS_POLL_MS: u64 = 5 * 60 * 1000;
/// A toast's body cap (`truncate(body, 140)`).
pub const BODY_MAX: usize = 140;
/// A channel toast's tag prefix (`community:${msg.id}`).
pub const ROOM_TAG: &str = "community:";
/// A DM toast's tag prefix (`community-dm:${dm.id}`).
pub const DM_TAG: &str = "community-dm:";

/// The store values the hook reads on mount.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotifyLocal {
    /// `readCommunityConsent()`.
    pub consent: Option<Consent>,
    /// `LS_ENABLED`, as stored.
    pub enabled: Option<String>,
    /// `LS_LAST_SEEN_BY_ROOM`, as stored.
    pub last_seen: Option<String>,
    /// `LS_LEGACY_LAST_SEEN`, as stored.
    pub legacy: Option<String>,
    /// `claudius.community.nick`, as stored (the nick's seed).
    pub nick: Option<String>,
}

impl NotifyLocal {
    /// The values from a store's `getItem`.
    pub fn read(get: impl Fn(&str) -> Option<String>) -> NotifyLocal {
        NotifyLocal {
            consent: Consent::parse(get(crate::page::LS_CONSENT).as_deref()),
            enabled: get(LS_ENABLED),
            last_seen: get(LS_LAST_SEEN_BY_ROOM),
            legacy: get(LS_LEGACY_LAST_SEEN),
            nick: get(crate::page::LS_NICK),
        }
    }
}

/// The stored watermarks (:259-269): an object's finite numeric values;
/// anything else (bad JSON, not an object, an array) is `{}`.
pub fn read_watermarks(raw: &str) -> IndexMap<String, f64> {
    let Ok(Value::Object(m)) = js::json_parse(raw) else {
        return IndexMap::new();
    };
    js::own_keys_order(&m)
        .into_iter()
        .filter_map(|(k, v)| {
            let n = v.as_f64().filter(|n| n.is_finite())?;
            Some((k.clone(), n))
        })
        .collect()
}

/// `JSON.stringify(lastSeenByRoom)`: the object's own-keys order (array
/// indices first, ascending, then the rest as inserted); a NaN watermark
/// prints `null`.
pub fn write_watermarks(map: &IndexMap<String, f64>) -> String {
    let mut keys: Vec<(&String, &f64)> = map.iter().collect();
    keys.sort_by_key(|(k, _)| js::array_index(k).map_or((1, 0), |i| (0, i)));
    let mut out = String::from("{");
    for (i, (k, v)) in keys.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&js::stringify(&Value::String(k.clone())));
        out.push(':');
        out.push_str(&js::number_to_string(*v));
    }
    out.push('}');
    out
}

/// `truncate(s, max)`: `s` when it's at most `max` UTF-16 units, else its
/// first `max - 1` and an ellipsis (a surrogate pair isn't split).
pub fn truncate(s: &str, max: usize) -> String {
    if types::utf16_len(s) <= max {
        return s.to_owned();
    }
    format!("{}\u{2026}", types::utf16_prefix(s, max.saturating_sub(1)))
}

/// JS truthiness of an optional string (`null` and `""` are false).
fn truthy(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}

/// Whether a toast's tag is one of the hook's (its click opens
/// `/community`).
pub fn is_community_tag(tag: &str) -> bool {
    tag.starts_with(ROOM_TAG) || tag.starts_with(DM_TAG)
}

/// A write to the per-room message cache (`community-messages-cache.ts`),
/// shared with the page.
#[derive(Clone, Debug, PartialEq)]
pub enum CacheOp {
    /// `appendMessageToCache(slug, msg)`.
    Append { slug: String, message: Message },
    /// `markMessageDeletedInCache(slug, id)`, at `Date.now()`.
    MarkDeleted { slug: String, id: String, at: f64 },
    /// `setRoomCacheEntry(slug, entry)`.
    Replace { slug: String, entry: RoomCache },
}

impl CacheOp {
    /// Applies the write; whether it schedules a persist (a duplicate
    /// append, or a delete that changes nothing, doesn't).
    pub fn apply(&self, cache: &mut IndexMap<String, RoomCache>) -> bool {
        match self {
            CacheOp::Append { slug, message } => {
                let entry = cache.entry(slug.clone()).or_insert_with(|| RoomCache {
                    messages: Vec::new(),
                    pinned_id: None,
                    has_more: true,
                });
                if entry.messages.iter().any(|m| m.id == message.id) {
                    return false;
                }
                entry.messages.push(message.clone());
                true
            }
            CacheOp::MarkDeleted { slug, id, at } => {
                let Some(entry) = cache.get_mut(slug) else {
                    return false;
                };
                let mut changed = false;
                for m in &mut entry.messages {
                    if m.id == *id && m.deleted_at.is_none() {
                        m.body.clear();
                        m.deleted_at = Some(*at);
                        changed = true;
                    }
                }
                if changed && entry.pinned_id.as_deref() == Some(id.as_str()) {
                    entry.pinned_id = None;
                }
                changed
            }
            CacheOp::Replace { slug, entry } => {
                cache.insert(slug.clone(), entry.clone());
                true
            }
        }
    }
}

/// An OS notification the hook builds (`new Notification(title, {body,
/// tag})`); its click raises the window and opens `/community`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotifyToast {
    pub tag: String,
    pub title: String,
    pub body: String,
}

/// What the model asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum NotifyReq {
    /// `localStorage.setItem` (`Some`) / `removeItem` (`None`).
    Store {
        key: &'static str,
        value: Option<String>,
    },
    /// The consent hydration's `GET /api/community/prefs`.
    Prefs,
    /// `GET <server>/rooms` now and every [`ROOMS_POLL_MS`], replacing any
    /// poll running.
    StartRooms { poll: u64 },
    /// `clearInterval` (the fetch in flight is dropped).
    StopRooms,
    /// `new EventSource(<server>/rooms/<room>/stream[?nick=])`.
    OpenStream {
        stream: u64,
        room: String,
        nick: Option<String>,
    },
    /// Every room stream's `es.close()`.
    CloseStreams,
    /// `new EventSource(<server>/dms/stream?for=<nick>)`, replacing the
    /// open one.
    OpenDmStream { stream: u64, nick: String },
    /// The DM stream's `es.close()`.
    CloseDmStream,
    /// A write to the shared message cache.
    Cache(CacheOp),
    /// An OS notification.
    Toast(NotifyToast),
}

/// An answer to a [`NotifyReq`].
#[derive(Clone, Debug, PartialEq)]
pub enum NotifyReply {
    /// The prefs (`None`: not ok, or it failed).
    Prefs(Option<Prefs>),
    /// A rooms fetch of the poll (`Err`: not ok or failed: the list stays).
    Rooms(u64, Result<Vec<Room>, String>),
    Stream(u64, StreamMsg),
    DmStream(u64, StreamMsg),
}

/// Where a channel message came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Live,
    Replay,
}

/// An incoming DM as `handleNewDm` reads it: a string `fromNick` (its
/// `.toLowerCase()` throws otherwise), the id as a template literal prints
/// it, and the body when it's a string (`truncate` throws on another,
/// after the count: no toast).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingDm {
    pub id: String,
    pub from_nick: String,
    pub body: Option<String>,
}

/// `JSON.parse(ev.data)` on the DM stream (:720): a `dm` frame's message,
/// or `None` (bad JSON, another type, or a frame the handler throws on).
pub fn parse_incoming_dm(data: &str) -> Option<IncomingDm> {
    let v = js::json_parse(data).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("dm") {
        return None;
    }
    let m = v.get("message")?;
    let from = m.get("fromNick")?.as_str()?.to_owned();
    Some(IncomingDm {
        id: js::to_string(m.get("id")),
        from_nick: from,
        body: m.get("body").and_then(Value::as_str).map(str::to_owned),
    })
}

/// The fanout's dependencies (`configured`, the rooms array, the room in
/// view, the nick).
type FanoutDeps = (bool, u64, Option<String>, Option<String>);

/// The hook (see the module docs).
#[derive(Clone, Debug)]
pub struct CommunityNotify {
    /// `getCommunityServerUrl()`.
    pub server_url: String,
    /// `readCommunityConsent()`, as last read.
    consent: Option<Consent>,
    /// The bell.
    enabled: bool,
    /// `mountFloor`: `Date.now()` at mount.
    mount_floor: f64,
    /// `lastSeenByRoom`.
    last_seen: IndexMap<String, f64>,
    /// `legacyFloor`.
    legacy_floor: Option<f64>,
    rooms: Vec<Room>,
    /// Bumped by each `setRooms` (a new array each time).
    rooms_gen: u64,
    unread_by_room: HashMap<String, u32>,
    unread_by_peer: HashMap<String, u32>,
    viewing_room: Option<String>,
    viewing_peer: Option<String>,
    my_nick: Option<String>,
    tickets: u64,
    clock: fn() -> f64,
    /// The rooms effect's `configured` as last run, and its poll.
    rooms_deps: Option<bool>,
    rooms_poll: Option<u64>,
    fanout_deps: Option<FanoutDeps>,
    /// The room streams open.
    streams: Vec<u64>,
    dm_deps: Option<(bool, Option<String>)>,
    dm_stream: Option<u64>,
}

impl CommunityNotify {
    /// The hook mounted over the store's values: the consent hydration's
    /// GET, the legacy watermark's removal, then the effects.
    pub fn mount(server_url: &str, local: NotifyLocal) -> (CommunityNotify, Vec<NotifyReq>) {
        Self::mount_with_clock(server_url, local, crate::page::now_ms)
    }

    /// [`Self::mount`] with `Date.now()` from `clock`.
    pub fn mount_with_clock(
        server_url: &str,
        local: NotifyLocal,
        clock: fn() -> f64,
    ) -> (CommunityNotify, Vec<NotifyReq>) {
        let mut out = vec![NotifyReq::Prefs];
        let legacy = local.legacy.as_deref().filter(|s| !s.is_empty());
        let legacy_floor = legacy.map(js::to_number).filter(|n| n.is_finite());
        if legacy.is_some() {
            out.push(NotifyReq::Store {
                key: LS_LEGACY_LAST_SEEN,
                value: None,
            });
        }
        let mut n = CommunityNotify {
            server_url: server_url.to_owned(),
            consent: local.consent,
            enabled: local.enabled.as_deref() == Some("1"),
            mount_floor: clock(),
            last_seen: local
                .last_seen
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(read_watermarks)
                .unwrap_or_default(),
            legacy_floor,
            rooms: Vec::new(),
            rooms_gen: 0,
            unread_by_room: HashMap::new(),
            unread_by_peer: HashMap::new(),
            viewing_room: None,
            viewing_peer: None,
            my_nick: local.nick.filter(|n| !n.is_empty()),
            tickets: 0,
            clock,
            rooms_deps: None,
            rooms_poll: None,
            fanout_deps: None,
            streams: Vec::new(),
            dm_deps: None,
            dm_stream: None,
        };
        out.extend(n.effects());
        (n, out)
    }

    fn ticket(&mut self) -> u64 {
        self.tickets += 1;
        self.tickets
    }

    fn now(&self) -> f64 {
        (self.clock)()
    }

    // ---- what the hook returns ---------------------------------------------------

    /// `configured`: the server URL is known and the user consented.
    pub fn configured(&self) -> bool {
        !self.server_url.is_empty() && self.consent == Some(Consent::Yes)
    }

    /// The bell.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// `unreadCount`: every room's and every DM thread's.
    pub fn unread_count(&self) -> u32 {
        self.unread_by_room.values().sum::<u32>() + self.unread_by_peer.values().sum::<u32>()
    }

    /// `unreadByRoom` (missing is zero).
    pub fn unread_by_room(&self) -> &HashMap<String, u32> {
        &self.unread_by_room
    }

    /// `unreadByPeer`, by lowercased nick (missing is zero).
    pub fn unread_by_peer(&self) -> &HashMap<String, u32> {
        &self.unread_by_peer
    }

    /// The nick the hook knows (`myNick`).
    pub fn my_nick(&self) -> Option<&str> {
        self.my_nick.as_deref()
    }

    pub fn viewing_room(&self) -> Option<&str> {
        self.viewing_room.as_deref()
    }

    pub fn viewing_peer(&self) -> Option<&str> {
        self.viewing_peer.as_deref()
    }

    /// The consent as last read.
    pub fn consent(&self) -> Option<Consent> {
        self.consent
    }

    /// The rooms the fanout covers.
    pub fn rooms(&self) -> &[Room] {
        &self.rooms
    }

    /// The watermarks (`lastSeenByRoom`).
    pub fn watermarks(&self) -> &IndexMap<String, f64> {
        &self.last_seen
    }

    /// The room streams open.
    pub fn open_streams(&self) -> usize {
        self.streams.len()
    }

    /// Whether the DM stream is open.
    pub fn dm_stream_open(&self) -> bool {
        self.dm_stream.is_some()
    }

    // ---- actions ---------------------------------------------------------------

    /// The consent as the store now holds it (the `storage` listener and
    /// the cross-hook event).
    pub fn set_consent(&mut self, consent: Option<Consent>) -> Vec<NotifyReq> {
        if self.consent == consent {
            return Vec::new();
        }
        self.consent = consent;
        self.effects()
    }

    /// `setEnabled(next)`: persisted, then set (the desktop's permission
    /// is already granted).
    pub fn set_enabled(&mut self, next: bool) -> Vec<NotifyReq> {
        self.enabled = next;
        vec![NotifyReq::Store {
            key: LS_ENABLED,
            value: Some(if next { "1" } else { "0" }.to_owned()),
        }]
    }

    /// `setViewingRoom(slug)`: a room in view is seen now (its watermark
    /// advances, its count clears); the fanout reopens without it.
    pub fn set_viewing_room(&mut self, slug: Option<String>) -> Vec<NotifyReq> {
        let mut out = Vec::new();
        if let Some(s) = truthy(&slug) {
            let s = s.to_owned();
            let now = self.now();
            out.extend(self.advance(&s, now));
            self.unread_by_room.remove(&s);
        }
        self.viewing_room = slug;
        out.extend(self.effects());
        out
    }

    /// `setViewingPeer(peer)`: a thread in view clears its count.
    pub fn set_viewing_peer(&mut self, peer: Option<String>) -> Vec<NotifyReq> {
        if let Some(p) = truthy(&peer) {
            self.unread_by_peer.remove(&p.to_lowercase());
        }
        self.viewing_peer = peer;
        Vec::new()
    }

    /// `setMyNick(nick)`: the streams reopen under it.
    pub fn set_my_nick(&mut self, nick: Option<String>) -> Vec<NotifyReq> {
        if self.my_nick == nick {
            return Vec::new();
        }
        self.my_nick = nick;
        self.effects()
    }

    /// An answer.
    pub fn reply(&mut self, reply: NotifyReply) -> Vec<NotifyReq> {
        match reply {
            NotifyReply::Prefs(prefs) => self.prefs(prefs),
            NotifyReply::Rooms(poll, rooms) => {
                if self.rooms_poll != Some(poll) {
                    return Vec::new();
                }
                match rooms {
                    Ok(rooms) => {
                        self.set_rooms(rooms);
                        self.effects()
                    }
                    Err(_) => Vec::new(),
                }
            }
            NotifyReply::Stream(id, msg) => {
                if !self.streams.contains(&id) {
                    return Vec::new();
                }
                match msg {
                    StreamMsg::Message(data) => self.room_frame(&data),
                    StreamMsg::Open | StreamMsg::Error => Vec::new(),
                }
            }
            NotifyReply::DmStream(id, msg) => {
                if self.dm_stream != Some(id) {
                    return Vec::new();
                }
                match msg {
                    StreamMsg::Message(data) => match parse_incoming_dm(&data) {
                        Some(dm) => self.handle_dm(dm),
                        None => Vec::new(),
                    },
                    StreamMsg::Open | StreamMsg::Error => Vec::new(),
                }
            }
        }
    }

    /// The hydration (:167-196): the server's choice is adopted only when
    /// the store has none.
    fn prefs(&mut self, prefs: Option<Prefs>) -> Vec<NotifyReq> {
        let Some(server) = prefs.and_then(|p| p.consent) else {
            return Vec::new();
        };
        if self.consent.is_some() {
            return Vec::new();
        }
        let mut out = vec![NotifyReq::Store {
            key: crate::page::LS_CONSENT,
            value: Some(server.as_str().to_owned()),
        }];
        out.extend(self.set_consent(Some(server)));
        out
    }

    fn set_rooms(&mut self, rooms: Vec<Room>) {
        self.rooms = rooms;
        self.rooms_gen += 1;
    }

    // ---- effects -----------------------------------------------------------------

    /// The effects whose dependencies changed, in the hook's order: the
    /// rooms, the fanout, the DM stream.
    pub fn effects(&mut self) -> Vec<NotifyReq> {
        let mut out = Vec::new();
        let configured = self.configured();
        // The rooms (:322), per `configured` (the URL doesn't change).
        if self.rooms_deps != Some(configured) {
            self.rooms_deps = Some(configured);
            if self.rooms_poll.take().is_some() {
                out.push(NotifyReq::StopRooms);
            }
            if configured {
                let poll = self.ticket();
                self.rooms_poll = Some(poll);
                out.push(NotifyReq::StartRooms { poll });
            } else {
                self.set_rooms(Vec::new());
            }
        }
        // The fanout (:584).
        let deps = (
            configured,
            self.rooms_gen,
            self.viewing_room.clone(),
            self.my_nick.clone(),
        );
        if self.fanout_deps.as_ref() != Some(&deps) {
            self.fanout_deps = Some(deps);
            if !self.streams.is_empty() {
                self.streams.clear();
                out.push(NotifyReq::CloseStreams);
            }
            if configured && !self.rooms.is_empty() {
                let nick = truthy(&self.my_nick).map(str::to_owned);
                let rooms: Vec<String> = self
                    .rooms
                    .iter()
                    .filter(|r| Some(&r.slug) != self.viewing_room.as_ref())
                    .map(|r| r.slug.clone())
                    .collect();
                for room in rooms {
                    let stream = self.ticket();
                    self.streams.push(stream);
                    out.push(NotifyReq::OpenStream {
                        stream,
                        room,
                        nick: nick.clone(),
                    });
                }
            }
        }
        // The DM stream (:712).
        let deps = (configured, self.my_nick.clone());
        if self.dm_deps.as_ref() != Some(&deps) {
            self.dm_deps = Some(deps);
            if self.dm_stream.take().is_some() {
                out.push(NotifyReq::CloseDmStream);
            }
            if let Some(nick) = truthy(&self.my_nick).filter(|_| configured) {
                let nick = nick.to_owned();
                let stream = self.ticket();
                self.dm_stream = Some(stream);
                out.push(NotifyReq::OpenDmStream { stream, nick });
            }
        }
        out
    }

    // ---- the fanout --------------------------------------------------------------

    /// `advanceWatermark(slug, ts)`: forward only (a NaN `ts` is stored, as
    /// `x >= NaN` is false), persisted on each change.
    fn advance(&mut self, slug: &str, ts: f64) -> Vec<NotifyReq> {
        if self.last_seen.get(slug).copied().unwrap_or(0.) >= ts {
            return Vec::new();
        }
        self.last_seen.insert(slug.to_owned(), ts);
        vec![NotifyReq::Store {
            key: LS_LAST_SEEN_BY_ROOM,
            value: Some(write_watermarks(&self.last_seen)),
        }]
    }

    /// `watermarkFor(slug)` over the watermarks as last rendered.
    fn watermark_for(&self, rendered: &IndexMap<String, f64>, slug: &str) -> f64 {
        match rendered.get(slug) {
            Some(v) => *v,
            None => self.legacy_floor.unwrap_or(self.mount_floor),
        }
    }

    /// `es.onmessage` of a room stream.
    fn room_frame(&mut self, data: &str) -> Vec<NotifyReq> {
        let Some(frame) = types::parse_frame(data) else {
            return Vec::new();
        };
        // The handler reads the watermarks through a ref updated on render:
        // within one frame, each message meets the watermark from before it.
        let rendered = self.last_seen.clone();
        let slug = frame
            .room_slug
            .as_ref()
            .and_then(Value::as_str)
            .map(str::to_owned);
        match frame.event {
            ChatEvent::Message(m) => self.handle_message(m, Source::Live, &rendered),
            ChatEvent::Replay { messages, .. } => {
                let mut out = Vec::new();
                for m in messages {
                    out.extend(self.handle_message(m, Source::Replay, &rendered));
                }
                out
            }
            ChatEvent::MessageDeleted { id } => match slug {
                Some(slug) => vec![NotifyReq::Cache(CacheOp::MarkDeleted {
                    slug,
                    id,
                    at: self.now(),
                })],
                None => Vec::new(),
            },
            ChatEvent::RoomReplaced { messages, pinned } => match slug {
                Some(slug) => {
                    self.unread_by_room.remove(&slug);
                    vec![NotifyReq::Cache(CacheOp::Replace {
                        slug,
                        entry: RoomCache {
                            messages,
                            pinned_id: pinned,
                            has_more: false,
                        },
                    })]
                }
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// `handleNewMessage(msg, source)`.
    fn handle_message(
        &mut self,
        msg: Message,
        source: Source,
        rendered: &IndexMap<String, f64>,
    ) -> Vec<NotifyReq> {
        let slug = msg.room_slug.clone();
        // Only what's strictly newer than the watermark (a NaN `createdAt`
        // passes: `NaN <= wm` is false).
        if msg.created_at <= self.watermark_for(rendered, &slug) {
            return Vec::new();
        }
        let mut out = vec![NotifyReq::Cache(CacheOp::Append {
            slug: slug.clone(),
            message: msg.clone(),
        })];
        let ours = truthy(&self.my_nick).is_some_and(|me| msg.nick == me);
        let in_view = self.viewing_room.as_deref() == Some(slug.as_str());
        out.extend(self.advance(&slug, msg.created_at));
        if ours || in_view || !self.enabled {
            return out;
        }
        *self.unread_by_room.entry(slug.clone()).or_insert(0) += 1;
        if source == Source::Live {
            out.push(NotifyReq::Toast(NotifyToast {
                tag: format!("{ROOM_TAG}{}", msg.id),
                title: format!("#{slug} \u{2014} {}", msg.nick),
                body: truncate(&msg.body, BODY_MAX),
            }));
        }
        out
    }

    /// `handleNewDm(dm)`.
    fn handle_dm(&mut self, dm: IncomingDm) -> Vec<NotifyReq> {
        let peer = dm.from_nick.to_lowercase();
        if truthy(&self.my_nick).is_some_and(|me| me.to_lowercase() == peer) {
            return Vec::new();
        }
        if truthy(&self.viewing_peer).is_some_and(|v| v.to_lowercase() == peer) {
            return Vec::new();
        }
        if !self.enabled {
            return Vec::new();
        }
        *self.unread_by_peer.entry(peer).or_insert(0) += 1;
        match dm.body {
            Some(body) => vec![NotifyReq::Toast(NotifyToast {
                tag: format!("{DM_TAG}{}", dm.id),
                title: format!("DM from @{}", dm.from_nick),
                body: truncate(&body, BODY_MAX),
            })],
            None => Vec::new(),
        }
    }
}
