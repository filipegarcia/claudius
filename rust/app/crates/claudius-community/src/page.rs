//! The Community page as a pure model: `app/community/page.tsx` (the
//! consent router, `useCommunityConsent`) over `CommunityChat.tsx` and its
//! `useCommunity` hook, with the per-room message cache
//! (`community-messages-cache.ts`).
//!
//! [`CommunityPage`] holds what the React tree holds (the `localStorage`
//! values, the hooks' state, the composer's and the nickname modal's);
//! every action returns the [`Req`]s the host carries out, and every
//! answer comes back as a [`Reply`]. The hooks' effects are worked out by
//! [`CommunityPage::effects`] after each change, from the state, as React
//! re-runs an effect when its dependencies change: the room's stream (one
//! per room and nick, use-community.ts:464), the admin's presence polling
//! (:522), the cache mirror (:508) and the one-shot auto backfill (:641).
//!
//! The direct messages (U16b) are [`crate::dms`]: [`Chat::dms`], their
//! effects after the room's. Seams left for the follow-ups: the community
//! notifications (U16c) get the viewed room, the open DM peer and the nick,
//! and fill [`crate::dms::Dms::unread_by_peer`]. The AdminPanel (U16d) is
//! [`crate::admin`]: [`Chat::panel`], its effects
//! ([`CommunityPage::panel_effects`]) after every change.

use std::collections::{HashMap, HashSet};

use claudius_agent::js;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::admin::{AdminAnswer, AdminPanel};
use crate::dms::{ConversationSummary, Dm, DmSent, Dms, LS_CURRENT_PEER};
use crate::types::{
    self, AUTO_BACKFILL_MIN_RECENT, CACHE_MAX_PER_ROOM, ChatEvent, CommunityState, Consent,
    MAX_BODY_LEN, Message, NICK_ERROR, PAGE_SIZE, Prefs, Room, is_valid_nick, message_of,
    utf16_len,
};

/// `LS_COMMUNITY_CONSENT_KEY` (use-community-consent.ts:33).
pub const LS_CONSENT: &str = "claudius.community.consent";
/// `LS_NICK` (use-community.ts:58).
pub const LS_NICK: &str = "claudius.community.nick";
/// `LS_CURRENT_ROOM` (use-community.ts:64).
pub const LS_CURRENT_ROOM: &str = "claudius.community.currentRoom";
/// `LS_LEGACY_ADMIN_TOKEN` (use-community.ts:69): removed on load.
pub const LS_LEGACY_ADMIN_TOKEN: &str = "claudius.community.adminToken";
/// `LS_MESSAGES_CACHE` (community-messages-cache.ts:19).
pub const LS_MESSAGES: &str = "claudius.community.messages";
/// The presence poll's interval (use-community.ts:539).
pub const PRESENCE_POLL_MS: u64 = 15_000;
/// `PERSIST_DEBOUNCE_MS` (community-messages-cache.ts:33).
pub const PERSIST_DEBOUNCE_MS: u64 = 500;

/// One room's cached view (`RoomCache`).
#[derive(Clone, Debug, PartialEq)]
pub struct RoomCache {
    pub messages: Vec<Message>,
    pub pinned_id: Option<String>,
    pub has_more: bool,
}

/// The `localStorage` values the page reads and writes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Local {
    /// `readCommunityConsent()`.
    pub consent: Option<Consent>,
    /// `readNickSnapshot()`: `Some("")` after "change" (the picker's reset).
    pub nick: Option<String>,
    /// `LS_CURRENT_ROOM`, as stored.
    pub current_room: Option<String>,
    /// `LS_CURRENT_PEER` (use-dms.ts:58), as stored.
    pub current_peer: Option<String>,
    /// The per-room cache (`getMessagesCache()`).
    pub cache: IndexMap<String, RoomCache>,
}

impl Local {
    /// The values from a store's `getItem`.
    pub fn read(get: impl Fn(&str) -> Option<String>) -> Local {
        Local {
            consent: Consent::parse(get(LS_CONSENT).as_deref()),
            nick: get(LS_NICK),
            current_room: get(LS_CURRENT_ROOM),
            current_peer: get(LS_CURRENT_PEER),
            cache: get(LS_MESSAGES)
                .map(|raw| read_cache(&raw))
                .unwrap_or_default(),
        }
    }
}

/// `readFromStorage()` (community-messages-cache.ts:41): the entries whose
/// `messages` is an array; a non-string `pinnedId` is null, a non-boolean
/// `hasMore` true. Anything else (bad JSON, not an object) is `{}`.
pub fn read_cache(raw: &str) -> IndexMap<String, RoomCache> {
    let Ok(Value::Object(m)) = js::json_parse(raw) else {
        return IndexMap::new();
    };
    m.into_iter()
        .filter_map(|(slug, v)| {
            let o = v.as_object()?;
            let messages = o.get("messages")?.as_array()?;
            Some((
                slug,
                RoomCache {
                    messages: messages.iter().filter_map(message_of).collect(),
                    pinned_id: o.get("pinnedId").and_then(Value::as_str).map(str::to_owned),
                    has_more: o.get("hasMore").and_then(Value::as_bool).unwrap_or(true),
                },
            ))
        })
        .collect()
}

/// `writeToStorage(cache)`: each room's last 200 messages, as JSON.
pub fn write_cache(cache: &IndexMap<String, RoomCache>) -> String {
    let mut out = Map::new();
    for (slug, e) in cache {
        let skip = e.messages.len().saturating_sub(CACHE_MAX_PER_ROOM);
        out.insert(
            slug.clone(),
            json!({
                "messages": e.messages[skip..].iter().map(Message::to_json).collect::<Vec<_>>(),
                "pinnedId": e.pinned_id,
                "hasMore": e.has_more,
            }),
        );
    }
    js::stringify(&Value::Object(out))
}

/// One event of a room's stream, as the hook's handlers take it.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamMsg {
    /// `es.onopen`.
    Open,
    /// `es.onmessage`'s `msg.data` (the default event type).
    Message(String),
    /// `es.onerror` (the browser reconnects unless it failed for good).
    Error,
}

/// An admin call's answer (`adminCall`, use-community.ts:667).
#[derive(Clone, Debug, PartialEq)]
pub enum AdminReply {
    Ok,
    /// `j.error ?? \`HTTP ${r.status}\``.
    Failed(String),
    /// The fetch rejected: the handler's `await` throws, nothing shows.
    Rejected,
}

/// The inline moderation calls (CommunityChat.tsx:129-188).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdminAction {
    Delete,
    Pin,
    Unpin,
    Ban,
}

impl AdminAction {
    /// `alert(\`${word} failed: ${r.error}\`)`.
    fn word(&self) -> &'static str {
        match self {
            AdminAction::Delete => "Delete",
            AdminAction::Pin => "Pin",
            AdminAction::Unpin => "Unpin",
            AdminAction::Ban => "Ban",
        }
    }

    /// The alert's text, when `reply` is a failure.
    pub(crate) fn failed(&self, reply: &AdminReply) -> Option<String> {
        match reply {
            AdminReply::Failed(e) => Some(format!("{} failed: {e}", self.word())),
            _ => None,
        }
    }
}

/// What the page asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    /// `localStorage.setItem` (`Some`) / `removeItem` (`None`).
    Store {
        key: &'static str,
        value: Option<String>,
    },
    /// `schedulePersist()`: write [`CommunityPage::cache_json`] under
    /// [`LS_MESSAGES`] after [`PERSIST_DEBOUNCE_MS`] of quiet.
    PersistCache,
    /// The consent hook's `GET /api/community/prefs`.
    ConsentPrefs,
    /// The chat hook's `GET /api/community/prefs` (the nick).
    NickPrefs,
    /// `PUT /api/community/prefs` with this body (best effort).
    PutPrefs(Value),
    /// `GET /api/community/admin/check`.
    AdminCheck,
    /// `GET <server>/rooms`.
    Rooms { ticket: u64 },
    /// `GET <server>/rooms/<room>/messages?before=&limit=50`.
    Older {
        ticket: u64,
        room: String,
        before: f64,
    },
    /// `POST <server>/rooms/<room>/messages {nick, body}`.
    Send {
        ticket: u64,
        room: String,
        nick: String,
        body: String,
    },
    /// `new EventSource(<server>/rooms/<room>/stream[?nick=])`, replacing
    /// the open one (closed first).
    OpenStream {
        stream: u64,
        room: String,
        nick: Option<String>,
    },
    /// `es.close()`.
    CloseStream,
    /// Poll `GET /api/community/admin/rooms/<room>/presence` now and every
    /// 15 s, replacing any poll running.
    StartPresence { poll: u64, room: String },
    /// `clearInterval`.
    StopPresence,
    /// `GET <server>/dms/conversations?for=<nick>` (aborting the one in
    /// flight).
    DmConversations { ticket: u64, nick: String },
    /// `GET <server>/dms/conversation?for=&with=&before=&limit=50`.
    DmOlder {
        ticket: u64,
        nick: String,
        peer: String,
        before: f64,
    },
    /// `POST <server>/dms {from, to, body}`.
    DmSend {
        ticket: u64,
        from: String,
        to: String,
        body: String,
    },
    /// `new EventSource(<server>/dms/stream?for=<nick>)`, replacing the
    /// open one (closed first).
    OpenDmStream { stream: u64, nick: String },
    /// The DM stream's `es.close()`.
    CloseDmStream,
    /// `/api/community/admin<path>` (`adminCall`).
    Admin {
        ticket: u64,
        method: &'static str,
        path: String,
        body: Option<Value>,
    },
    /// The AdminPanel's `/api/community/admin<path>` (`adminCall`, its
    /// answer's data read: [`crate::admin`]).
    Panel {
        ticket: u64,
        method: &'static str,
        path: String,
        body: Option<Value>,
    },
}

/// An answer to a [`Req`].
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The consent hook's GET: the prefs, or none (`!r.ok`, or it failed).
    ConsentPrefs(Option<Prefs>),
    /// The chat hook's GET.
    NickPrefs(Option<Prefs>),
    /// `!!d.configured` (false on any failure).
    AdminCheck(bool),
    Rooms(u64, Result<Vec<Room>, String>),
    Older(u64, Result<Vec<Message>, String>),
    Sent(u64, Result<(), String>),
    Stream(u64, StreamMsg),
    /// A presence answer's `nicks` (`None`: not ok, not an array, failed).
    Presence(u64, Option<Vec<String>>),
    Admin(u64, AdminReply),
    /// The conversation list (`None`: leave it as it is).
    DmConversations(u64, Option<Vec<ConversationSummary>>),
    DmOlder(u64, Result<Vec<Dm>, String>),
    DmSent(u64, DmSent),
    DmStream(u64, StreamMsg),
    /// An AdminPanel call's answer.
    Panel(u64, AdminAnswer),
}

/// The composer's state (Composer.tsx:24).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Composer {
    pub value: String,
    pub busy: bool,
    pub err: Option<String>,
    /// The send in flight: its ticket and the value it sent.
    pending: Option<(u64, String)>,
    /// How many sends have settled, either way: after each, `send()` pulls
    /// the focus back to the textarea (Composer.tsx:76-79), which the view
    /// does when this moves.
    pub settled: u64,
}

/// The nickname picker's state (NicknameModal.tsx:20).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NickModal {
    pub value: String,
    pub err: Option<String>,
}

/// An `alert()` / `confirm()` the page shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Alert(String),
    /// `handleBan`'s confirm (CommunityChat.tsx:173).
    Ban {
        nick: String,
    },
    /// The AdminPanel's kill switch (AdminPanel.tsx:248).
    Disable,
    /// "Clear all messages" (AdminPanel.tsx:308).
    Clear {
        room: String,
    },
    /// "Compact" (AdminPanel.tsx:324).
    Compact {
        room: String,
        keep: f64,
    },
}

impl Dialog {
    pub fn message(&self) -> String {
        match self {
            Dialog::Alert(m) => m.clone(),
            Dialog::Ban { nick } => format!(
                "Ban \"{nick}\" (nick + last-known IP) and delete all their previous messages?"
            ),
            Dialog::Disable => crate::admin::DISABLE_CONFIRM.to_owned(),
            Dialog::Clear { room } => {
                format!("Hard-delete EVERY message in #{room}? This is irreversible.")
            }
            Dialog::Compact { room, keep } => format!(
                "Trim #{room} to the most recent {} messages? Older history will be permanently deleted.",
                js::number_to_string(*keep)
            ),
        }
    }
}

/// `CommunityChat` mounted (consent "yes"): `useCommunity`'s state and the
/// page's own.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    /// `enabled && SERVER_URL.length > 0`.
    pub configured: bool,
    pub is_admin: bool,
    pub rooms: Vec<Room>,
    pub rooms_error: Option<String>,
    pub current_room: String,
    pub messages: Vec<Message>,
    pub pinned_id: Option<String>,
    pub connected: bool,
    pub has_more: bool,
    pub loading_older: bool,
    /// The admin's presence roster for the room.
    pub members: Vec<String>,
    pub community_state: CommunityState,
    pub composer: Composer,
    /// The composers of the rooms left: what is typed in a room stays there
    /// (GF420).
    kept: HashMap<String, Composer>,
    pub nick_modal: NickModal,
    /// The shield toggle.
    pub admin_open: bool,
    /// The AdminPanel (U16d), mounted while `admin_open && is_admin`
    /// ([`CommunityPage::panel_effects`]).
    pub panel: Option<AdminPanel>,
    pub dialog: Option<Dialog>,
    /// `useDMs` (U16b), the DM thread's and the New DM modal's state.
    pub dms: Dms,
    pub(crate) rooms_ticket: u64,
    /// The presence answers taken (each a new `members` array).
    pub(crate) presence_answers: u64,
    older_ticket: Option<(u64, String)>,
    /// `autoBackfilledRoomsRef`.
    auto_backfilled: HashSet<String>,
    /// The open stream: its id, room and nick param.
    stream: Option<(u64, String, Option<String>)>,
    /// The presence poll running: its id and room.
    presence: Option<(u64, String)>,
    /// The admin calls in flight.
    admin_calls: Vec<(u64, AdminAction)>,
}

impl CommunityPage {
    /// The admin calls still in flight, when the page is left.
    pub(crate) fn take_admin_calls(&mut self) -> Vec<(u64, AdminAction)> {
        let c = self.chat.as_mut();
        c.map(|c| std::mem::take(&mut c.admin_calls))
            .unwrap_or_default()
    }
}

impl Chat {
    /// `currentRoomName` (CommunityChat.tsx:525).
    pub fn room_name(&self) -> String {
        self.rooms
            .iter()
            .find(|r| r.slug == self.current_room)
            .and_then(|r| r.name.clone())
            .unwrap_or_else(|| format!("#{}", self.current_room))
    }

    /// `currentRoomDescription`.
    pub fn room_description(&self) -> String {
        self.rooms
            .iter()
            .find(|r| r.slug == self.current_room)
            .and_then(|r| r.description.clone())
            .unwrap_or_default()
    }

    /// The pinned message, when it's in the buffer (CommunityChat.tsx:121).
    pub fn pinned_message(&self) -> Option<&Message> {
        let id = self.pinned_id.as_deref()?;
        self.messages.iter().find(|m| m.id == id)
    }

    /// The composer's `disabled` prop: `!connected ||
    /// !communityState.enabled`.
    pub fn composer_disabled(&self) -> bool {
        !self.connected || !self.community_state.enabled
    }
}

/// The page (see the module docs).
#[derive(Clone, Debug)]
pub struct CommunityPage {
    /// `getCommunityServerUrl()`.
    pub server_url: String,
    pub local: Local,
    /// `useCommunityConsent`'s `hydrated`.
    pub hydrated: bool,
    pub chat: Option<Chat>,
    pub(crate) tickets: u64,
    clock: fn() -> f64,
    /// The cache as last mirrored, to skip writes that change nothing.
    mirrored: bool,
}

/// `Date.now()`.
pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_millis() as f64)
}

impl CommunityPage {
    /// The page mounted over the store's values: the consent GET, the
    /// legacy token's removal, and the chat when already opted in.
    pub fn mount(server_url: &str, local: Local) -> (CommunityPage, Vec<Req>) {
        Self::mount_with_clock(server_url, local, now_ms)
    }

    /// [`Self::mount`] with `Date.now()` from `clock` from the start (a
    /// stored DM peer's first page is asked for on mount).
    pub fn mount_with_clock(
        server_url: &str,
        local: Local,
        clock: fn() -> f64,
    ) -> (CommunityPage, Vec<Req>) {
        let mut page = CommunityPage {
            server_url: server_url.to_owned(),
            local,
            hydrated: false,
            chat: None,
            tickets: 0,
            clock,
            mirrored: false,
        };
        let mut out = vec![
            Req::Store {
                key: LS_LEGACY_ADMIN_TOKEN,
                value: None,
            },
            Req::ConsentPrefs,
        ];
        out.extend(page.sync_chat());
        (page, out)
    }

    /// `Date.now()` for the page (tests).
    pub fn set_clock(&mut self, clock: fn() -> f64) {
        self.clock = clock;
    }

    pub fn now(&self) -> f64 {
        (self.clock)()
    }

    /// `consent`.
    pub fn consent(&self) -> Option<Consent> {
        self.local.consent
    }

    /// The nick (`null` and `""` are both "no nickname").
    pub fn nick(&self) -> Option<&str> {
        self.local.nick.as_deref().filter(|n| !n.is_empty())
    }

    fn ticket(&mut self) -> u64 {
        self.tickets += 1;
        self.tickets
    }

    /// The page leaves the screen: the stream and the poll stop.
    pub fn unmount(&mut self) -> Vec<Req> {
        match self.chat.take() {
            Some(c) => close_reqs(&c),
            None => Vec::new(),
        }
    }

    // ---- consent (use-community-consent.ts) ---------------------------------

    /// `writeLocal(value)`: the store, then the chat mounts or unmounts.
    fn write_consent(&mut self, value: Option<Consent>) -> Vec<Req> {
        self.local.consent = value;
        let mut out = vec![Req::Store {
            key: LS_CONSENT,
            value: value.map(|c| c.as_str().to_owned()),
        }];
        out.extend(self.sync_chat());
        out
    }

    fn put_consent(value: Option<Consent>) -> Req {
        Req::PutPrefs(json!({ "consent": value.map(Consent::as_str) }))
    }

    /// "Connect".
    pub fn accept(&mut self) -> Vec<Req> {
        let mut out = self.write_consent(Some(Consent::Yes));
        out.push(Self::put_consent(Some(Consent::Yes)));
        out
    }

    /// "No thanks" / "Disconnect from community".
    pub fn decline(&mut self) -> Vec<Req> {
        let mut out = self.write_consent(Some(Consent::No));
        out.push(Self::put_consent(Some(Consent::No)));
        out
    }

    /// "Change my mind".
    pub fn reset(&mut self) -> Vec<Req> {
        let mut out = self.write_consent(None);
        out.push(Self::put_consent(None));
        out
    }

    /// The consent GET settled (:158-185): a fresh device adopts the
    /// server's choice, a local choice the server lacks is synced up;
    /// `hydrated` either way.
    fn consent_prefs(&mut self, prefs: Option<Prefs>) -> Vec<Req> {
        let mut out = Vec::new();
        if let Some(p) = prefs {
            let local = self.local.consent;
            match (local, p.consent) {
                (None, Some(server)) => out.extend(self.write_consent(Some(server))),
                (Some(l), None) => out.push(Self::put_consent(Some(l))),
                _ => {}
            }
        }
        self.hydrated = true;
        out
    }

    /// Mounts `CommunityChat` when the consent is "yes", unmounts it
    /// otherwise.
    fn sync_chat(&mut self) -> Vec<Req> {
        let want = self.local.consent == Some(Consent::Yes);
        match (want, self.chat.is_some()) {
            (true, false) => self.mount_chat(),
            (false, true) => self.unmount(),
            _ => Vec::new(),
        }
    }

    fn mount_chat(&mut self) -> Vec<Req> {
        // `readInitialRoom()`.
        let current_room = self
            .local
            .current_room
            .clone()
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| "general".to_owned());
        let cached = self.local.cache.get(&current_room).cloned();
        let configured = !self.server_url.is_empty();
        let rooms_ticket = self.ticket();
        self.chat = Some(Chat {
            configured,
            is_admin: false,
            rooms: Vec::new(),
            rooms_error: None,
            messages: cached
                .as_ref()
                .map(|c| c.messages.clone())
                .unwrap_or_default(),
            pinned_id: cached.as_ref().and_then(|c| c.pinned_id.clone()),
            has_more: cached.as_ref().is_none_or(|c| c.has_more),
            current_room: current_room.clone(),
            connected: false,
            loading_older: false,
            members: Vec::new(),
            community_state: CommunityState::default(),
            composer: Composer::default(),
            kept: HashMap::new(),
            nick_modal: NickModal::default(),
            admin_open: false,
            panel: None,
            presence_answers: 0,
            dialog: None,
            dms: Dms::new(self.local.current_peer.as_deref()),
            rooms_ticket,
            older_ticket: None,
            auto_backfilled: HashSet::new(),
            stream: None,
            presence: None,
            admin_calls: Vec::new(),
        });
        let mut out = vec![
            Req::AdminCheck,
            Req::NickPrefs,
            Req::Store {
                key: LS_CURRENT_ROOM,
                value: Some(current_room),
            },
        ];
        if configured {
            out.push(Req::Rooms {
                ticket: rooms_ticket,
            });
        }
        out.extend(self.effects());
        out
    }

    // ---- the chat's effects ----------------------------------------------------

    /// The effects whose dependencies changed: `useCommunity`'s, then
    /// `useDMs`' ([`crate::dms`]).
    pub fn effects(&mut self) -> Vec<Req> {
        let mut out = self.room_effects();
        out.extend(self.dm_effects());
        out
    }

    /// `useCommunity`'s effects, in the hook's order: the stream, the cache
    /// mirror, the presence poll, the auto backfill.
    fn room_effects(&mut self) -> Vec<Req> {
        let mut out = Vec::new();
        let nick = self.local.nick.clone().filter(|n| !n.is_empty());
        let stream_id = self.ticket();
        let Some(c) = self.chat.as_mut() else {
            return out;
        };
        // The stream (:464): per room and nick.
        let want = c.configured.then(|| (c.current_room.clone(), nick.clone()));
        let have = c.stream.as_ref().map(|(_, r, n)| (r.clone(), n.clone()));
        if want != have {
            match want {
                Some((room, nick)) => {
                    c.stream = Some((stream_id, room.clone(), nick.clone()));
                    out.push(Req::OpenStream {
                        stream: stream_id,
                        room,
                        nick,
                    });
                }
                None => {
                    c.stream = None;
                    out.push(Req::CloseStream);
                }
            }
        }
        // The cache mirror (:508).
        let entry = RoomCache {
            messages: c.messages.clone(),
            pinned_id: c.pinned_id.clone(),
            has_more: c.has_more,
        };
        if !self.mirrored || self.local.cache.get(&c.current_room) != Some(&entry) {
            self.local.cache.insert(c.current_room.clone(), entry);
            self.mirrored = true;
            out.push(Req::PersistCache);
        }
        // The presence poll (:522).
        let want = (c.configured && c.is_admin).then(|| c.current_room.clone());
        let have = c.presence.as_ref().map(|(_, r)| r.clone());
        if want != have {
            match want {
                Some(room) => {
                    c.presence = Some((stream_id, room.clone()));
                    out.push(Req::StartPresence {
                        poll: stream_id,
                        room,
                    });
                }
                None => {
                    c.presence = None;
                    out.push(Req::StopPresence);
                }
            }
        }
        // The auto backfill (:641).
        let mut backfill = false;
        if c.configured && c.connected && !c.auto_backfilled.contains(&c.current_room) {
            c.auto_backfilled.insert(c.current_room.clone());
            backfill = c.messages.len() < AUTO_BACKFILL_MIN_RECENT && c.has_more;
        }
        if backfill {
            out.extend(self.load_older());
        }
        out
    }

    /// The cache as `writeToStorage` writes it.
    pub fn cache_json(&self) -> String {
        write_cache(&self.local.cache)
    }

    // ---- nick (use-community.ts:163-250) -------------------------------------

    /// `setNick(next)`: the store, then the user settings (`null` for
    /// `""`, the "change" reset).
    pub fn set_nick(&mut self, next: &str) -> Vec<Req> {
        let was = self.nick().is_some();
        self.local.nick = Some(next.to_owned());
        if was
            && next.is_empty()
            && let Some(c) = self.chat.as_mut()
        {
            // The picker mounts again, empty.
            c.nick_modal = NickModal::default();
        }
        let payload = if next.is_empty() {
            json!({ "nick": null })
        } else {
            json!({ "nick": next })
        };
        let mut out = vec![
            Req::Store {
                key: LS_NICK,
                value: Some(next.to_owned()),
            },
            Req::PutPrefs(payload),
        ];
        out.extend(self.effects());
        out
    }

    /// The nick GET settled (:183-227): a fresh device adopts the saved
    /// nick; a local one the server lacks is synced up.
    fn nick_prefs(&mut self, prefs: Option<Prefs>) -> Vec<Req> {
        let Some(p) = prefs else {
            return Vec::new();
        };
        let local = self.nick().map(str::to_owned);
        match (local, p.nick) {
            (None, Some(server)) => {
                self.local.nick = Some(server.clone());
                let mut out = vec![Req::Store {
                    key: LS_NICK,
                    value: Some(server),
                }];
                out.extend(self.effects());
                out
            }
            (Some(local), None) => vec![Req::PutPrefs(json!({ "nick": local }))],
            _ => Vec::new(),
        }
    }

    /// The picker's input (spaces become hyphens, 20 units at most).
    pub fn type_nick(&mut self, text: &str) {
        if let Some(c) = self.chat.as_mut() {
            c.nick_modal.value = types::rewrite_nick_input(text);
            c.nick_modal.err = None;
        }
    }

    /// The picker's "Join" (NicknameModal.tsx:27).
    pub fn submit_nick(&mut self) -> Vec<Req> {
        let Some(c) = self.chat.as_mut() else {
            return Vec::new();
        };
        let v = js::trim(&c.nick_modal.value).to_owned();
        if !is_valid_nick(&v) {
            c.nick_modal.err = Some(NICK_ERROR.to_owned());
            return Vec::new();
        }
        self.set_nick(&v)
    }

    // ---- rooms ---------------------------------------------------------------------

    /// A room clicked: any open DM thread closes (CommunityChat.tsx:244),
    /// then `setCurrentRoom` (with the render-time reset of :354): the old
    /// room's view into the cache, the new one's out of it.
    pub fn select_room(&mut self, slug: &str) -> Vec<Req> {
        let mut out = self.open_dm(None);
        let Some(c) = self.chat.as_mut() else {
            return out;
        };
        if c.current_room == slug {
            return out;
        }
        self.local.cache.insert(
            c.current_room.clone(),
            RoomCache {
                messages: std::mem::take(&mut c.messages),
                pinned_id: c.pinned_id.take(),
                has_more: c.has_more,
            },
        );
        let cached = self.local.cache.get(slug).cloned();
        // `settled` counts for the focus, which a room's change doesn't move.
        let settled = c.composer.settled;
        let next = c.kept.remove(slug).unwrap_or_default();
        let left = std::mem::replace(&mut c.composer, next);
        c.composer.settled = settled;
        c.kept.insert(c.current_room.clone(), left);
        c.current_room = slug.to_owned();
        c.messages = cached
            .as_ref()
            .map(|e| e.messages.clone())
            .unwrap_or_default();
        c.pinned_id = cached.as_ref().and_then(|e| e.pinned_id.clone());
        c.connected = false;
        c.has_more = cached.as_ref().is_none_or(|e| e.has_more);
        c.loading_older = false;
        c.older_ticket = None;
        c.members.clear();
        self.local.current_room = Some(slug.to_owned());
        out.push(Req::Store {
            key: LS_CURRENT_ROOM,
            value: Some(slug.to_owned()),
        });
        out.extend(self.effects());
        out
    }

    // ---- messages ------------------------------------------------------------------

    /// `loadOlder()` (:578): the page before the oldest message, once at a
    /// time, while there's more.
    pub fn load_older(&mut self) -> Vec<Req> {
        let ticket = self.ticket();
        let now = self.now();
        let Some(c) = self.chat.as_mut() else {
            return Vec::new();
        };
        if !c.configured || c.loading_older || !c.has_more {
            return Vec::new();
        }
        c.loading_older = true;
        let before = c.messages.first().map_or(now, |m| m.created_at);
        c.older_ticket = Some((ticket, c.current_room.clone()));
        vec![Req::Older {
            ticket,
            room: c.current_room.clone(),
            before,
        }]
    }

    /// `applyEvent(ev, slug)` for a frame of the room's stream.
    fn apply_frame(&mut self, data: &str) -> Vec<Req> {
        let now = self.now();
        let Some(c) = self.chat.as_mut() else {
            return Vec::new();
        };
        let Some(frame) = types::parse_frame(data) else {
            return Vec::new();
        };
        if !frame.applies_to(&c.current_room) {
            return Vec::new();
        }
        match frame.event {
            ChatEvent::Replay { messages, pinned } => {
                c.messages = types::merge_replay_messages(&c.messages, &messages);
                c.pinned_id = pinned;
            }
            ChatEvent::RoomReplaced { messages, pinned } => {
                c.messages = messages;
                c.pinned_id = pinned;
                c.has_more = false;
            }
            ChatEvent::Message(m) => {
                if !c.messages.iter().any(|x| x.id == m.id) {
                    c.messages.push(m);
                }
            }
            ChatEvent::MessageDeleted { id } => {
                for m in c.messages.iter_mut().filter(|m| m.id == id) {
                    m.body.clear();
                    m.deleted_at = Some(m.deleted_at.unwrap_or(now));
                }
                if c.pinned_id.as_deref() == Some(id.as_str()) {
                    c.pinned_id = None;
                }
            }
            ChatEvent::MessagePinned { id } => c.pinned_id = id,
            ChatEvent::MessageUnpinned => c.pinned_id = None,
            ChatEvent::CommunityState(s) => c.community_state = s,
            ChatEvent::Other => return Vec::new(),
        }
        self.effects()
    }

    // ---- the composer (Composer.tsx) ------------------------------------------------

    /// Typing: the value (`maxLength` 2000), the error cleared.
    pub fn type_message(&mut self, text: &str) {
        if let Some(c) = self.chat.as_mut() {
            c.composer.value = types::utf16_prefix(text, MAX_BODY_LEN).to_owned();
            c.composer.err = None;
        }
    }

    /// Whether the textarea takes input: a nick, connected, enabled.
    pub fn can_type(&self) -> bool {
        self.nick().is_some() && self.chat.as_ref().is_some_and(|c| !c.composer_disabled())
    }

    /// The send button's `disabled`.
    pub fn send_disabled(&self) -> bool {
        let Some(c) = self.chat.as_ref() else {
            return true;
        };
        !self.can_type() || c.composer.busy || js::trim(&c.composer.value).is_empty()
    }

    /// The composer's placeholder.
    pub fn composer_placeholder(&self) -> &'static str {
        if self.nick().is_none() {
            "Pick a nickname to chat\u{2026}"
        } else if self.chat.as_ref().is_none_or(Chat::composer_disabled) {
            "Disconnected\u{2026}"
        } else {
            "Say something. Enter to send, Shift+Enter for newline."
        }
    }

    /// The counter under the composer: `value.length/2000`.
    pub fn composer_count(&self) -> String {
        let n = self
            .chat
            .as_ref()
            .map_or(0, |c| utf16_len(&c.composer.value));
        format!("{n}/{MAX_BODY_LEN}")
    }

    /// Enter / the send button (`send()`, Composer.tsx:62): the trimmed
    /// body, once at a time; `community.send`'s own refusals settle at once.
    pub fn send(&mut self) -> Vec<Req> {
        let ticket = self.ticket();
        let nick = self.nick().map(str::to_owned);
        let Some(c) = self.chat.as_mut() else {
            return Vec::new();
        };
        let body = js::trim(&c.composer.value).to_owned();
        if body.is_empty() || c.composer.busy {
            return Vec::new();
        }
        c.composer.busy = true;
        c.composer.err = None;
        c.composer.pending = Some((ticket, c.composer.value.clone()));
        let refusal = if !c.configured {
            Some("chat server not configured")
        } else if nick.is_none() {
            Some("pick a nickname first")
        } else {
            None
        };
        if let Some(e) = refusal {
            return self.reply(Reply::Sent(ticket, Err(e.to_owned())));
        }
        vec![Req::Send {
            ticket,
            room: c.current_room.clone(),
            nick: nick.unwrap_or_default(),
            body,
        }]
    }

    // ---- DMs and moderation ---------------------------------------------------------

    /// `handleSelectNick(peer)` (CommunityChat.tsx:156): the peer a DM
    /// thread opens with ([`CommunityPage::open_dm`]), unless it's empty or
    /// the user's own nick.
    pub fn select_nick(&self, peer: &str) -> Option<String> {
        let target = js::trim(peer);
        if target.is_empty() {
            return None;
        }
        if let Some(n) = self.nick()
            && target.to_lowercase() == n.to_lowercase()
        {
            return None;
        }
        Some(target.to_owned())
    }

    /// `refreshRooms()`: the rooms fetched again (the one in flight
    /// aborted).
    pub(crate) fn refresh_rooms(&mut self) -> Vec<Req> {
        let ticket = self.ticket();
        match self.chat.as_mut() {
            Some(c) if c.configured => {
                c.rooms_ticket = ticket;
                vec![Req::Rooms { ticket }]
            }
            _ => Vec::new(),
        }
    }

    /// The shield button.
    pub fn toggle_admin(&mut self) {
        if let Some(c) = self.chat.as_mut() {
            c.admin_open = !c.admin_open;
        }
    }

    fn admin_call(
        &mut self,
        action: AdminAction,
        method: &'static str,
        path: String,
        body: Option<Value>,
    ) -> Vec<Req> {
        let ticket = self.ticket();
        let Some(c) = self.chat.as_mut() else {
            return Vec::new();
        };
        if !c.is_admin {
            // `{ ok: false, error: "not admin on this install" }`.
            c.dialog = Some(Dialog::Alert(format!(
                "{} failed: not admin on this install",
                action.word()
            )));
            return Vec::new();
        }
        c.admin_calls.push((ticket, action));
        vec![Req::Admin {
            ticket,
            method,
            path,
            body,
        }]
    }

    /// A message's trash button (`handleDelete`).
    pub fn delete_message(&mut self, id: &str) -> Vec<Req> {
        let path = format!("/messages/{}/delete", encode(id));
        self.admin_call(AdminAction::Delete, "POST", path, None)
    }

    /// A message's pin button (`handlePin`).
    pub fn pin_message(&mut self, id: &str) -> Vec<Req> {
        let path = format!("/messages/{}/pin", encode(id));
        self.admin_call(AdminAction::Pin, "POST", path, None)
    }

    /// The pinned banner's X (`handleUnpin`).
    pub fn unpin(&mut self) -> Vec<Req> {
        let Some(room) = self.chat.as_ref().map(|c| c.current_room.clone()) else {
            return Vec::new();
        };
        let path = format!("/rooms/{}/unpin", encode(&room));
        self.admin_call(AdminAction::Unpin, "POST", path, None)
    }

    /// A message's ban button: the confirm first (`handleBan`).
    pub fn ask_ban(&mut self, nick: &str) {
        if let Some(c) = self.chat.as_mut() {
            c.dialog = Some(Dialog::Ban {
                nick: nick.to_owned(),
            });
        }
    }

    /// The open dialog answered (`true`: OK).
    pub fn answer_dialog(&mut self, ok: bool) -> Vec<Req> {
        let Some(d) = self.chat.as_mut().and_then(|c| c.dialog.take()) else {
            return Vec::new();
        };
        match d {
            Dialog::Ban { nick } if ok => {
                // `ban("nick", nick.toLowerCase(), { purgeMessages: true })`:
                // `reason: undefined` drops out of the JSON.
                let body = json!({
                    "kind": "nick",
                    "value": nick.to_lowercase(),
                    "purgeMessages": true,
                });
                self.admin_call(AdminAction::Ban, "POST", "/bans".into(), Some(body))
            }
            d @ (Dialog::Disable | Dialog::Clear { .. } | Dialog::Compact { .. }) if ok => {
                self.panel_confirmed(d)
            }
            _ => Vec::new(),
        }
    }

    // ---- answers ---------------------------------------------------------------------

    /// Takes an answer to one of the page's requests.
    pub fn reply(&mut self, reply: Reply) -> Vec<Req> {
        match reply {
            Reply::ConsentPrefs(p) => self.consent_prefs(p),
            Reply::NickPrefs(p) => self.nick_prefs(p),
            Reply::AdminCheck(admin) => {
                let Some(c) = self.chat.as_mut() else {
                    return Vec::new();
                };
                c.is_admin = admin;
                self.effects()
            }
            Reply::Rooms(ticket, r) => {
                let Some(c) = self.chat.as_mut() else {
                    return Vec::new();
                };
                if c.rooms_ticket != ticket {
                    return Vec::new();
                }
                match r {
                    Ok(rooms) => {
                        c.rooms = rooms;
                        c.rooms_error = None;
                    }
                    Err(e) => c.rooms_error = Some(e),
                }
                Vec::new()
            }
            Reply::Older(ticket, r) => {
                let Some(c) = self.chat.as_mut() else {
                    return Vec::new();
                };
                if c.older_ticket.as_ref().map(|(t, _)| *t) != Some(ticket) {
                    return Vec::new();
                }
                c.older_ticket = None;
                c.loading_older = false;
                if let Ok(page) = r {
                    let seen: HashSet<String> = c.messages.iter().map(|m| m.id.clone()).collect();
                    let n = page.len();
                    let mut fresh: Vec<Message> =
                        page.into_iter().filter(|m| !seen.contains(&m.id)).collect();
                    fresh.append(&mut c.messages);
                    c.messages = fresh;
                    if n < PAGE_SIZE {
                        c.has_more = false;
                    }
                }
                self.effects()
            }
            Reply::Sent(ticket, r) => {
                let Some(c) = self.chat.as_mut() else {
                    return Vec::new();
                };
                // The room it was sent in can be another one by now.
                let all = std::iter::once(&mut c.composer).chain(c.kept.values_mut());
                let of = |b: &&mut Composer| b.pending.as_ref().is_some_and(|(t, _)| *t == ticket);
                let Some(b) = all.into_iter().find(of) else {
                    return Vec::new();
                };
                let sent = b.pending.take().map(|(_, sent)| sent);
                b.busy = false;
                match r {
                    Ok(()) => {
                        if Some(&b.value) == sent.as_ref() {
                            b.value.clear();
                        }
                    }
                    Err(e) => b.err = Some(e),
                }
                b.settled += 1;
                Vec::new()
            }
            Reply::Stream(id, msg) => {
                let Some(c) = self.chat.as_mut() else {
                    return Vec::new();
                };
                if c.stream.as_ref().map(|(s, ..)| *s) != Some(id) {
                    return Vec::new();
                }
                match msg {
                    StreamMsg::Open => {
                        c.connected = true;
                        self.effects()
                    }
                    StreamMsg::Error => {
                        c.connected = false;
                        Vec::new()
                    }
                    StreamMsg::Message(data) => self.apply_frame(&data),
                }
            }
            Reply::Presence(poll, nicks) => {
                let Some(c) = self.chat.as_mut() else {
                    return Vec::new();
                };
                if c.presence.as_ref().map(|(p, _)| *p) == Some(poll)
                    && let Some(n) = nicks
                {
                    c.members = n;
                    c.presence_answers += 1;
                }
                Vec::new()
            }
            Reply::DmConversations(ticket, list) => self.dm_conversations(ticket, list),
            Reply::DmOlder(ticket, r) => self.dm_older(ticket, r),
            Reply::DmSent(ticket, r) => self.dm_sent(ticket, r),
            Reply::DmStream(stream, msg) => self.dm_stream(stream, msg),
            Reply::Panel(ticket, r) => self.panel_reply(ticket, r),
            Reply::Admin(ticket, r) => {
                let Some(c) = self.chat.as_mut() else {
                    return Vec::new();
                };
                let Some(i) = c.admin_calls.iter().position(|(t, _)| *t == ticket) else {
                    return Vec::new();
                };
                let (_, action) = c.admin_calls.remove(i);
                c.dialog = action.failed(&r).map(Dialog::Alert).or(c.dialog.take());
                Vec::new()
            }
        }
    }
}

/// What closing the chat stops.
fn close_reqs(c: &Chat) -> Vec<Req> {
    let mut out = Vec::new();
    if c.stream.is_some() {
        out.push(Req::CloseStream);
    }
    if c.presence.is_some() {
        out.push(Req::StopPresence);
    }
    if c.dms.stream_open() {
        out.push(Req::CloseDmStream);
    }
    out
}

/// `encodeURIComponent` (a Rust string has no lone surrogate).
pub fn encode(s: &str) -> String {
    claudius_core::js_string::encode_uri_component(s).unwrap_or_default()
}
