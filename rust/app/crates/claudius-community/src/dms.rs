//! Direct messages (U16b): `lib/client/use-dms.ts` and what
//! `CommunityChat.tsx`, `DMThread.tsx` and `NewDMModal.tsx` keep of their
//! own, as part of the page model ([`CommunityPage`]).
//!
//! - [`Dm`], [`ConversationSummary`] and the DM stream's frames
//!   (`lib/shared/community.ts`'s `DM`, `ConversationSummary`,
//!   `DMStreamEvent`), read as leniently as the page's casts;
//! - [`Dms`]: the hook's state (the conversation list, the open peer and
//!   its thread, the per-nick stream), the thread's draft
//!   ([`DmThread`]) and the New DM modal ([`NewDm`]);
//! - the actions on [`CommunityPage`]: [`CommunityPage::open_dm`]
//!   (`setCurrentPeer`, which a clicked nickname, a conversation row, a
//!   room click and a sent New DM all go through),
//!   [`CommunityPage::load_older_dms`], the thread's send and the modal's.
//!
//! The hook's effects run from [`CommunityPage::effects`], after the
//! room's, in the hook's order: the conversation list (per nick and
//! refresh), the persisted peer, the thread's first page, the stream (per
//! nick and open peer: the TS reopens it when the peer changes, as its
//! handler closes over the peer).
//!
//! The unread counts are U16c's (the community notifications open their
//! own DM stream): [`Dms::unread_by_peer`] is where the list reads them,
//! and [`Dms::current_peer`] the thread being read.

use std::collections::HashMap;

use claudius_agent::js;
use serde_json::{Map, Value, json};

use crate::page::{CommunityPage, Req, StreamMsg};
use crate::types::is_valid_nick;

/// `LS_CURRENT_PEER` (use-dms.ts:58).
pub const LS_CURRENT_PEER: &str = "claudius.community.currentPeer";
/// The thread's page size (use-dms.ts:228, :241).
pub const DM_PAGE_SIZE: usize = 50;
/// NewDMModal.tsx:32.
pub const INVALID_PEER: &str = "invalid nickname (1-20 chars, [A-Za-z0-9_-], not reserved)";
/// NewDMModal.tsx:36.
pub const EMPTY_BODY: &str = "can't send an empty message";
/// NewDMModal.tsx:43.
pub const SELF_DM: &str = "can't DM yourself";
/// `sendDm`'s refusals (use-dms.ts:344-345).
pub const NOT_CONFIGURED: &str = "chat not configured";
pub const NO_NICK: &str = "pick a nickname first";

/// `DM`. `created_at` is NaN when absent; `deleted_at` is `Some` when not
/// null / absent (`!= null`).
#[derive(Clone, Debug, PartialEq)]
pub struct Dm {
    pub id: String,
    pub from_nick: String,
    pub to_nick: String,
    pub body: String,
    pub created_at: f64,
    pub deleted_at: Option<f64>,
}

impl Dm {
    /// `message.deletedAt != null` (DMThread.tsx:176).
    pub fn is_deleted(&self) -> bool {
        self.deleted_at.is_some()
    }

    /// The DM as the chat server sends it (the wire order).
    pub fn to_json(&self) -> Value {
        let num = |n: f64| {
            serde_json::Number::from_f64(n)
                .map(Value::Number)
                .unwrap_or(Value::Null)
        };
        json!({
            "id": self.id,
            "fromNick": self.from_nick,
            "toNick": self.to_nick,
            "body": self.body,
            "createdAt": num(self.created_at),
            "deletedAt": self.deleted_at.map_or(Value::Null, num),
        })
    }
}

/// `ConversationSummary`.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationSummary {
    pub peer_nick: String,
    pub last_message: Dm,
}

impl ConversationSummary {
    /// The row's second line (CommunityChat.tsx:285, :316):
    /// `lastMessage.deletedAt ? "(deleted)" : lastMessage.body`, then
    /// `preview || " "`. One line (`truncate` collapses the newlines).
    pub fn preview(&self) -> String {
        let deleted = self
            .last_message
            .deleted_at
            .is_some_and(|d| d != 0. && !d.is_nan());
        let p = if deleted {
            "(deleted)".to_owned()
        } else {
            self.last_message.body.clone()
        };
        if p.is_empty() {
            " ".to_owned()
        } else {
            p.split(['\n', '\r', '\t']).collect::<Vec<_>>().join(" ")
        }
    }
}

/// `String(v)`, `""` for absent / null.
fn text(m: &Map<String, Value>, key: &str) -> String {
    match m.get(key) {
        None | Some(Value::Null) => String::new(),
        v => js::to_string(v),
    }
}

fn number(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// One DM (anything not an object is dropped).
pub fn dm_of(v: &Value) -> Option<Dm> {
    let m = v.as_object()?;
    Some(Dm {
        id: text(m, "id"),
        from_nick: text(m, "fromNick"),
        to_nick: text(m, "toNick"),
        body: text(m, "body"),
        created_at: number(m.get("createdAt")),
        deleted_at: match m.get("deletedAt") {
            None | Some(Value::Null) => None,
            v => Some(number(v)),
        },
    })
}

/// An array of DMs (`[]` for anything that isn't one).
pub fn dms_of(v: Option<&Value>) -> Vec<Dm> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(dm_of).collect())
        .unwrap_or_default()
}

/// `/dms/conversations`' answer as the hook reads it (use-dms.ts:150):
/// `data.conversations` of a truthy body. `None` leaves the list as it
/// is: a falsy body, and (where the TS would set a non-array and then
/// fail to render it) anything but an array. A row without a
/// `lastMessage` object reads as an empty DM.
pub fn conversations_of(v: &Value) -> Option<Vec<ConversationSummary>> {
    if !js::truthy(v) {
        return None;
    }
    let a = v.get("conversations")?.as_array()?;
    Some(
        a.iter()
            .filter_map(|c| {
                let m = c.as_object()?;
                Some(ConversationSummary {
                    peer_nick: text(m, "peerNick"),
                    last_message: m.get("lastMessage").and_then(dm_of).unwrap_or(Dm {
                        id: String::new(),
                        from_nick: String::new(),
                        to_nick: String::new(),
                        body: String::new(),
                        created_at: f64::NAN,
                        deleted_at: None,
                    }),
                })
            })
            .collect(),
    )
}

/// A DM stream frame (`DMStreamEvent`).
#[derive(Clone, Debug, PartialEq)]
pub enum DmEvent {
    /// `{type: "dm", message}`.
    Dm(Dm),
    /// `{type: "dm_deleted", id}` (a string id; another never matches).
    Deleted(Option<String>),
    /// Any other `type`: nothing happens.
    Other,
}

/// `JSON.parse(msg.data)` and the handler's reading of it (use-dms.ts:304);
/// `None` where its `try` swallows the frame: bad JSON, `null`, or a `dm`
/// whose `message` has no string `fromNick` / `toNick` (`.toLowerCase()`
/// throws).
pub fn parse_dm_frame(data: &str) -> Option<DmEvent> {
    let v = js::json_parse(data).ok()?;
    if v.is_null() {
        return None;
    }
    Some(match v.get("type").and_then(Value::as_str) {
        Some("dm") => {
            let m = v.get("message")?;
            let o = m.as_object()?;
            if !o.get("fromNick").is_some_and(Value::is_string)
                || !o.get("toNick").is_some_and(Value::is_string)
            {
                return None;
            }
            DmEvent::Dm(dm_of(m)?)
        }
        Some("dm_deleted") => {
            DmEvent::Deleted(v.get("id").and_then(Value::as_str).map(str::to_owned))
        }
        _ => DmEvent::Other,
    })
}

/// A DM send's answer (`sendDm`).
#[derive(Clone, Debug, PartialEq)]
pub enum DmSent {
    Ok,
    /// `j.error ?? \`HTTP ${r.status}\``, or one of `sendDm`'s refusals.
    Failed(String),
    /// The fetch rejected: `sendDm` doesn't catch it, so the caller's
    /// `setSending(false)` / `setBusy(false)` never runs.
    Rejected,
}

/// DMThread's own state (DMThread.tsx:35-37): mounted while a peer is
/// open, kept across a switch to another peer (the component isn't keyed).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DmThread {
    pub draft: String,
    pub sending: bool,
    pub send_err: Option<String>,
    pending: Option<u64>,
}

/// NewDMModal's state (NewDMModal.tsx:23-26), fresh on each open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewDm {
    pub peer: String,
    pub body: String,
    pub busy: bool,
    pub err: Option<String>,
    /// Which opening this is (a send that settles after a close and a
    /// reopen doesn't touch the new one).
    pub instance: u64,
}

impl NewDm {
    /// The Send button's `disabled` (NewDMModal.tsx:123).
    pub fn send_disabled(&self) -> bool {
        self.busy || js::trim(&self.peer).is_empty() || js::trim(&self.body).is_empty()
    }
}

/// `useDMs`' state, the thread's and the modal's (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct Dms {
    pub conversations: Vec<ConversationSummary>,
    pub current_peer: Option<String>,
    pub messages: Vec<Dm>,
    pub has_more: bool,
    pub loading_older: bool,
    pub connected: bool,
    /// `Some` while a thread shows.
    pub thread: Option<DmThread>,
    /// `Some` while the New DM modal is open.
    pub new_dm: Option<NewDm>,
    /// `notifications.unreadByPeer`: unread DMs per lowercased peer nick.
    /// U16c fills it; the list draws a badge for a count over 0.
    pub unread_by_peer: HashMap<String, u32>,
    /// `prevConfigured`.
    configured: bool,
    /// `streamKey`: the nick while configured.
    stream_key: Option<String>,
    /// `conversationsRefetchTrigger`.
    refetch: u64,
    /// The list effect's dependencies as last run (nick, trigger).
    list_deps: Option<(String, u64)>,
    /// The list fetch in flight (an older one is aborted).
    list_ticket: Option<u64>,
    /// The peer as last persisted.
    persisted: Option<Option<String>>,
    /// `autoLoadedFor`.
    auto_loaded_for: Option<String>,
    /// The page fetch in flight.
    older_ticket: Option<u64>,
    /// The stream effect's dependencies as last run (nick, peer).
    stream_deps: Option<(String, Option<String>)>,
    /// The open stream's id.
    stream: Option<u64>,
    /// The modal's send in flight: its ticket, peer and instance.
    new_dm_pending: Option<(u64, String, u64)>,
    new_dm_instances: u64,
}

impl Dms {
    /// The hook mounted, its peer from the store (`readInitialPeer`: none
    /// for a missing or empty key).
    pub fn new(stored_peer: Option<&str>) -> Dms {
        let current_peer = stored_peer.filter(|p| !p.is_empty()).map(str::to_owned);
        Dms {
            thread: current_peer.as_ref().map(|_| DmThread::default()),
            conversations: Vec::new(),
            current_peer,
            messages: Vec::new(),
            has_more: true,
            loading_older: false,
            connected: false,
            new_dm: None,
            unread_by_peer: HashMap::new(),
            configured: false,
            stream_key: None,
            refetch: 0,
            list_deps: None,
            list_ticket: None,
            persisted: None,
            auto_loaded_for: None,
            older_ticket: None,
            stream_deps: None,
            stream: None,
            new_dm_pending: None,
            new_dm_instances: 0,
        }
    }

    /// Whether `peer` is the open thread's (`currentPeer?.toLowerCase() ===
    /// peer.toLowerCase()`).
    pub fn is_current(&self, peer: &str) -> bool {
        self.current_peer
            .as_deref()
            .is_some_and(|c| c.to_lowercase() == peer.to_lowercase())
    }

    /// `notifications.unreadByPeer?.[peer.toLowerCase()] ?? 0`.
    pub fn unread(&self, peer: &str) -> u32 {
        self.unread_by_peer
            .get(&peer.to_lowercase())
            .copied()
            .unwrap_or(0)
    }

    /// The open peer when truthy (not empty).
    fn peer(&self) -> Option<&str> {
        self.current_peer.as_deref().filter(|p| !p.is_empty())
    }

    /// Whether a stream is open (tests).
    pub fn stream_open(&self) -> bool {
        self.stream.is_some()
    }

    /// `setCurrentPeer(peer)` (use-dms.ts:185): the thread's state reset
    /// (a page in flight is dropped); DMThread mounts or unmounts. An
    /// empty peer (a conversation row without a `peerNick`) is falsy: no
    /// thread, as `dms.currentPeer ? <DMThread/> : …` has it.
    fn set_current_peer(&mut self, peer: Option<String>) {
        self.current_peer = peer;
        self.messages.clear();
        self.has_more = true;
        self.loading_older = false;
        self.older_ticket = None;
        match (self.peer().is_some(), self.thread.is_some()) {
            (true, false) => self.thread = Some(DmThread::default()),
            (false, true) => self.thread = None,
            _ => {}
        }
    }
}

/// `encodeURIComponent`.
fn enc(s: &str) -> String {
    crate::page::encode(s)
}

/// The request URLs (use-dms.ts), each through `withCommunityClientParam`.
pub mod url {
    use super::enc;
    use claudius_agent::js;
    use claudius_core::community::with_client_param;

    /// `` `${SERVER}/dms/conversations?for=${enc(nick)}` ``.
    pub fn conversations(server: &str, nick: &str, client: &str) -> String {
        with_client_param(
            &format!("{server}/dms/conversations?for={}", enc(nick)),
            client,
        )
    }

    /// `` `${SERVER}/dms/conversation?for=&with=&before=${enc(String(oldest))}&limit=50` ``.
    pub fn conversation(server: &str, nick: &str, peer: &str, before: f64, client: &str) -> String {
        with_client_param(
            &format!(
                "{server}/dms/conversation?for={}&with={}&before={}&limit=50",
                enc(nick),
                enc(peer),
                enc(&js::number_to_string(before))
            ),
            client,
        )
    }

    /// `` `${SERVER}/dms/stream?for=${enc(nick)}` ``.
    pub fn stream(server: &str, nick: &str, client: &str) -> String {
        with_client_param(&format!("{server}/dms/stream?for={}", enc(nick)), client)
    }

    /// `` `${SERVER}/dms` ``.
    pub fn send(server: &str, client: &str) -> String {
        with_client_param(&format!("{server}/dms"), client)
    }

    /// `JSON.stringify({ from: nick, to, body })`.
    pub fn send_body(from: &str, to: &str, body: &str) -> String {
        js::stringify(&serde_json::json!({ "from": from, "to": to, "body": body }))
    }
}

impl CommunityPage {
    /// `dms.configured`: consent (the chat is mounted), a server URL and a
    /// nick.
    pub fn dms_configured(&self) -> bool {
        self.nick().is_some() && self.chat.as_ref().is_some_and(|c| c.configured)
    }

    /// The DM state, while the chat is mounted.
    pub fn dms(&self) -> Option<&Dms> {
        self.chat.as_ref().map(|c| &c.dms)
    }

    fn dms_mut(&mut self) -> Option<&mut Dms> {
        self.chat.as_mut().map(|c| &mut c.dms)
    }

    /// The hook's effects (see the module docs), with its two render-time
    /// resets first: the list cleared when it stops being configured, and
    /// `connected` dropped when the stream's key changes.
    pub(crate) fn dm_effects(&mut self) -> Vec<Req> {
        let configured = self.dms_configured();
        let nick = self.nick().map(str::to_owned);
        let mut out = Vec::new();
        let Some(chat) = self.chat.as_mut() else {
            return out;
        };
        let tickets = &mut self.tickets;
        let mut next = || {
            *tickets += 1;
            *tickets
        };
        let d = &mut chat.dms;
        if d.configured != configured {
            d.configured = configured;
            if !configured {
                d.conversations.clear();
            }
        }
        let key = nick.clone().filter(|_| configured);
        if d.stream_key != key {
            d.stream_key = key;
            d.connected = false;
        }
        // The conversation list (:136).
        let want = nick.clone().filter(|_| configured).map(|n| (n, d.refetch));
        if want != d.list_deps {
            d.list_deps = want.clone();
            d.list_ticket = None;
            if let Some((nick, _)) = want {
                let ticket = next();
                d.list_ticket = Some(ticket);
                out.push(Req::DmConversations { ticket, nick });
            }
        }
        // The persisted peer (:197).
        if d.persisted.as_ref() != Some(&d.current_peer) {
            d.persisted = Some(d.current_peer.clone());
            self.local.current_peer = d.current_peer.clone();
            out.push(Req::Store {
                key: LS_CURRENT_PEER,
                value: d.current_peer.clone().filter(|p| !p.is_empty()),
            });
        }
        // The thread's first page (:265).
        let mut first_page = false;
        match d.peer().map(str::to_owned) {
            None => d.auto_loaded_for = None,
            Some(p) if d.auto_loaded_for.as_ref() != Some(&p) => {
                d.auto_loaded_for = Some(p);
                first_page = true;
            }
            Some(_) => {}
        }
        if first_page {
            // `void loadOlder()`: its "not configured" answer is dropped, the
            // peer still counts as loaded.
            out.extend(self.load_older_dms());
        }
        // The stream (:292).
        self.tickets += 1;
        let stream = self.tickets;
        let Some(d) = self.dms_mut() else {
            return out;
        };
        let want = nick
            .filter(|_| configured)
            .map(|n| (n, d.current_peer.clone()));
        if want != d.stream_deps {
            d.stream_deps = want.clone();
            match want {
                Some((nick, _)) => {
                    d.stream = Some(stream);
                    out.push(Req::OpenDmStream { stream, nick });
                }
                None => {
                    if d.stream.take().is_some() {
                        out.push(Req::CloseDmStream);
                    }
                }
            }
        }
        out
    }

    /// `setCurrentPeer(peer)`: a conversation row, a clicked nickname
    /// (after [`CommunityPage::select_nick`]), the thread's back arrow
    /// (`None`), a room click (`None`), a sent New DM.
    pub fn open_dm(&mut self, peer: Option<String>) -> Vec<Req> {
        let Some(d) = self.dms_mut() else {
            return Vec::new();
        };
        d.set_current_peer(peer);
        self.effects()
    }

    /// `loadOlder()` (use-dms.ts:215): the 50 DMs before the oldest one
    /// shown (now when none), once at a time, while there's more.
    pub fn load_older_dms(&mut self) -> Vec<Req> {
        let configured = self.dms_configured();
        let nick = self.nick().map(str::to_owned);
        let now = self.now();
        self.tickets += 1;
        let ticket = self.tickets;
        let Some(d) = self.dms_mut() else {
            return Vec::new();
        };
        let (Some(nick), Some(peer), true) = (nick, d.peer().map(str::to_owned), configured) else {
            return Vec::new();
        };
        if d.loading_older || !d.has_more {
            return Vec::new();
        }
        d.loading_older = true;
        d.older_ticket = Some(ticket);
        // `messages[0]?.createdAt ?? Date.now()`.
        let before = d
            .messages
            .first()
            .map(|m| m.created_at)
            .filter(|t| !t.is_nan())
            .unwrap_or(now);
        vec![Req::DmOlder {
            ticket,
            nick,
            peer,
            before,
        }]
    }

    // ---- the thread (DMThread.tsx) --------------------------------------------------

    /// Typing in the thread's box (no `maxLength`; the error stays).
    pub fn type_dm(&mut self, text: &str) {
        if let Some(t) = self.dms_mut().and_then(|d| d.thread.as_mut()) {
            t.draft = text.to_owned();
        }
    }

    /// The thread's send button's `disabled` (DMThread.tsx:158).
    pub fn dm_send_disabled(&self) -> bool {
        let configured = self.dms_configured();
        self.dms()
            .and_then(|d| d.thread.as_ref())
            .is_none_or(|t| t.sending || js::trim(&t.draft).is_empty() || !configured)
    }

    /// The thread's placeholder: `` `Message @${peer}…` ``.
    pub fn dm_placeholder(&self) -> String {
        let peer = self
            .dms()
            .and_then(|d| d.current_peer.clone())
            .unwrap_or_default();
        format!("Message @{peer}\u{2026}")
    }

    /// Enter in the thread's box / its send button (`send()`, :64): the
    /// trimmed draft to the open peer, not while one is sending.
    pub fn send_dm(&mut self) -> Vec<Req> {
        let configured = self.dms_configured();
        let nick = self.nick().map(str::to_owned);
        self.tickets += 1;
        let ticket = self.tickets;
        let Some(d) = self.dms_mut() else {
            return Vec::new();
        };
        let Some(peer) = d.current_peer.clone() else {
            return Vec::new();
        };
        let Some(t) = d.thread.as_mut() else {
            return Vec::new();
        };
        let body = js::trim(&t.draft).to_owned();
        if body.is_empty() || t.sending {
            return Vec::new();
        }
        t.sending = true;
        t.send_err = None;
        t.pending = Some(ticket);
        match refusal(configured, nick.as_deref()) {
            Some(e) => self.dm_sent(ticket, DmSent::Failed(e.to_owned())),
            None => vec![Req::DmSend {
                ticket,
                from: nick.unwrap_or_default(),
                to: peer,
                body,
            }],
        }
    }

    // ---- the New DM modal (NewDMModal.tsx) --------------------------------------------

    /// The "+" (disabled unless configured): the modal, empty.
    pub fn open_new_dm(&mut self) {
        if !self.dms_configured() {
            return;
        }
        if let Some(d) = self.dms_mut() {
            d.new_dm_instances += 1;
            d.new_dm = Some(NewDm {
                instance: d.new_dm_instances,
                ..NewDm::default()
            });
        }
    }

    /// The backdrop, the X, Cancel.
    pub fn close_new_dm(&mut self) {
        if let Some(d) = self.dms_mut() {
            d.new_dm = None;
        }
    }

    /// The "To" field.
    pub fn type_new_dm_peer(&mut self, text: &str) {
        if let Some(m) = self.dms_mut().and_then(|d| d.new_dm.as_mut()) {
            m.peer = text.to_owned();
        }
    }

    /// The "Message" field.
    pub fn type_new_dm_body(&mut self, text: &str) {
        if let Some(m) = self.dms_mut().and_then(|d| d.new_dm.as_mut()) {
            m.body = text.to_owned();
        }
    }

    /// Send / Cmd+Enter (`submit`, :28): the checks in the TS's order, then
    /// the first message; a sent one closes the modal and opens its thread.
    pub fn submit_new_dm(&mut self) -> Vec<Req> {
        let configured = self.dms_configured();
        let nick = self.nick().map(str::to_owned);
        self.tickets += 1;
        let ticket = self.tickets;
        let Some(d) = self.dms_mut() else {
            return Vec::new();
        };
        let Some(m) = d.new_dm.as_mut() else {
            return Vec::new();
        };
        if m.busy {
            return Vec::new();
        }
        let peer = js::trim(&m.peer).to_owned();
        let body = js::trim(&m.body).to_owned();
        if !is_valid_nick(&peer) {
            m.err = Some(INVALID_PEER.to_owned());
            return Vec::new();
        }
        if body.is_empty() {
            m.err = Some(EMPTY_BODY.to_owned());
            return Vec::new();
        }
        if let Some(n) = &nick
            && peer.to_lowercase() == n.to_lowercase()
        {
            m.err = Some(SELF_DM.to_owned());
            return Vec::new();
        }
        m.busy = true;
        m.err = None;
        d.new_dm_pending = Some((ticket, peer.clone(), m.instance));
        match refusal(configured, nick.as_deref()) {
            Some(e) => self.dm_sent(ticket, DmSent::Failed(e.to_owned())),
            None => vec![Req::DmSend {
                ticket,
                from: nick.unwrap_or_default(),
                to: peer,
                body,
            }],
        }
    }

    // ---- answers ------------------------------------------------------------------------

    /// The list's answer: set unless stale or `None`.
    pub(crate) fn dm_conversations(
        &mut self,
        ticket: u64,
        list: Option<Vec<ConversationSummary>>,
    ) -> Vec<Req> {
        let Some(d) = self.dms_mut() else {
            return Vec::new();
        };
        if d.list_ticket != Some(ticket) {
            return Vec::new();
        }
        d.list_ticket = None;
        if let Some(l) = list {
            d.conversations = l;
        }
        Vec::new()
    }

    /// A page's answer (`loadOlder`'s `try`): the new DMs before the
    /// shown ones; under 50 means the start. An error changes nothing.
    pub(crate) fn dm_older(&mut self, ticket: u64, r: Result<Vec<Dm>, String>) -> Vec<Req> {
        let Some(d) = self.dms_mut() else {
            return Vec::new();
        };
        if d.older_ticket != Some(ticket) {
            return Vec::new();
        }
        d.older_ticket = None;
        d.loading_older = false;
        if let Ok(page) = r {
            let n = page.len();
            let mut fresh: Vec<Dm> = page
                .into_iter()
                .filter(|m| !d.messages.iter().any(|x| x.id == m.id))
                .collect();
            fresh.append(&mut d.messages);
            d.messages = fresh;
            if n < DM_PAGE_SIZE {
                d.has_more = false;
            }
        }
        self.effects()
    }

    /// A send's answer, the thread's or the modal's.
    pub(crate) fn dm_sent(&mut self, ticket: u64, r: DmSent) -> Vec<Req> {
        let Some(d) = self.dms_mut() else {
            return Vec::new();
        };
        if let Some(t) = d.thread.as_mut()
            && t.pending == Some(ticket)
        {
            t.pending = None;
            match r {
                DmSent::Ok => {
                    t.sending = false;
                    t.draft.clear();
                }
                DmSent::Failed(e) => {
                    t.sending = false;
                    t.send_err = Some(e);
                }
                DmSent::Rejected => {}
            }
            return Vec::new();
        }
        let Some((t, peer, instance)) = d.new_dm_pending.clone() else {
            return Vec::new();
        };
        if t != ticket {
            return Vec::new();
        }
        d.new_dm_pending = None;
        match r {
            // `onSent(peer)`: the modal closes (even one opened again
            // meanwhile) and the thread opens.
            DmSent::Ok => {
                d.new_dm = None;
                self.open_dm(Some(peer))
            }
            DmSent::Failed(e) => {
                if let Some(m) = d.new_dm.as_mut().filter(|m| m.instance == instance) {
                    m.busy = false;
                    m.err = Some(e);
                }
                Vec::new()
            }
            DmSent::Rejected => Vec::new(),
        }
    }

    /// An event of the DM stream (use-dms.ts:300-334).
    pub(crate) fn dm_stream(&mut self, stream: u64, msg: StreamMsg) -> Vec<Req> {
        let now = self.now();
        let Some(d) = self.dms_mut() else {
            return Vec::new();
        };
        if d.stream != Some(stream) {
            return Vec::new();
        }
        match msg {
            StreamMsg::Open => {
                d.connected = true;
                Vec::new()
            }
            StreamMsg::Error => {
                d.connected = false;
                Vec::new()
            }
            StreamMsg::Message(data) => {
                let Some(ev) = parse_dm_frame(&data) else {
                    return Vec::new();
                };
                match ev {
                    DmEvent::Dm(m) => {
                        let me = d
                            .stream_deps
                            .as_ref()
                            .map(|(n, _)| n.to_lowercase())
                            .unwrap_or_default();
                        let peer = if m.from_nick.to_lowercase() == me {
                            &m.to_nick
                        } else {
                            &m.from_nick
                        };
                        // `currentPeer && …`.
                        if d.peer().is_some()
                            && d.is_current(peer)
                            && !d.messages.iter().any(|x| x.id == m.id)
                        {
                            d.messages.push(m);
                        }
                        // `refreshConversations()`.
                        d.refetch += 1;
                        self.effects()
                    }
                    DmEvent::Deleted(id) => {
                        for m in d
                            .messages
                            .iter_mut()
                            .filter(|m| id.as_deref() == Some(m.id.as_str()))
                        {
                            m.body.clear();
                            m.deleted_at = Some(m.deleted_at.unwrap_or(now));
                        }
                        Vec::new()
                    }
                    DmEvent::Other => Vec::new(),
                }
            }
        }
    }
}

/// `sendDm`'s own refusals, in its order.
fn refusal(configured: bool, nick: Option<&str>) -> Option<&'static str> {
    if !configured {
        Some(NOT_CONFIGURED)
    } else if nick.is_none() {
        Some(NO_NICK)
    } else {
        None
    }
}
