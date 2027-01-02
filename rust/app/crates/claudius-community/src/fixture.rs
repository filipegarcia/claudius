//! [`FixtureCommunityData`]: the page's data from memory, for the view
//! tests, the screenshots and the app without an engine. Rooms and
//! messages live in a `Mutex`; a stream opens with a `replay` of its room
//! and then carries what [`FixtureCommunityData::push`] and a send add; the
//! prefs and the admin check answer what was set. The DMs work as the chat
//! server's (`chat-server/src/db.ts`): the conversation list newest first,
//! a thread page oldest first, a sent DM to both nicks' streams (which
//! replay nothing).

use std::sync::{Arc, Mutex};

use futures::future::{BoxFuture, FutureExt as _};
use futures::stream::{BoxStream, StreamExt as _};
use serde_json::{Value, json};

use crate::admin::AdminAnswer;
use crate::data::CommunityData;
use crate::dms::{ConversationSummary, Dm, DmSent};
use crate::page::{AdminReply, StreamMsg};
use crate::types::{Message, Prefs, Room};

struct State {
    rooms: Result<Vec<Room>, String>,
    messages: Vec<Message>,
    prefs: Option<Prefs>,
    /// The prefs GET waits (the page stays hydrating) while set...
    prefs_held: bool,
    /// ...and these are the GETs waiting.
    prefs_waiting: Vec<futures::channel::oneshot::Sender<()>>,
    admin: bool,
    presence: Vec<String>,
    /// The stream's open connections: room and sender.
    streams: Vec<(String, tokio::sync::mpsc::UnboundedSender<StreamMsg>)>,
    /// Every request made: `(what, detail)`.
    log: Vec<(String, String)>,
    /// What a send answers (`None`: accepted).
    send_error: Option<String>,
    /// A stream doesn't open (stays connecting) when set.
    offline: bool,
    next_id: u64,
    /// Every DM, in insertion order.
    dms: Vec<Dm>,
    /// The DM streams open: nick and sender.
    dm_streams: Vec<(String, tokio::sync::mpsc::UnboundedSender<StreamMsg>)>,
    /// What a DM send answers instead of storing it.
    dm_send_reply: Option<DmSent>,
    /// The conversation list answers nothing (a failed fetch) when set.
    dm_list_down: bool,
    /// A sent DM's `createdAt`.
    dm_clock: fn() -> f64,
    /// The chat server's admin side (the AdminPanel's calls).
    admin_db: AdminDb,
}

/// The admin endpoints' data, as the chat server keeps it: the bans, the
/// banned words, each room's members, and the errors to answer instead.
#[derive(Default)]
pub struct AdminDb {
    pub bans: Vec<Value>,
    pub words: Vec<Value>,
    /// Each room's `members` answer.
    pub members: Vec<(String, Vec<Value>)>,
    /// `(method path, error)`: answered `{error}` with a 400 instead.
    pub errors: Vec<(String, String)>,
    /// The paths whose fetch rejects (a network failure).
    pub rejects: Vec<String>,
    /// The `purgedCount` a ban answers.
    pub purged: u64,
    next_ban: u64,
}

/// See the module docs.
#[derive(Clone)]
pub struct FixtureCommunityData {
    server_url: String,
    state: Arc<Mutex<State>>,
}

/// A message of the fixture's.
pub fn msg(id: &str, room: &str, nick: &str, body: &str, created_at: f64) -> Message {
    Message {
        id: id.into(),
        room_slug: room.into(),
        nick: nick.into(),
        body: body.into(),
        is_admin: false,
        created_at,
        deleted_at: None,
    }
}

/// A DM of the fixture's.
pub fn dm(id: &str, from: &str, to: &str, body: &str, created_at: f64) -> Dm {
    Dm {
        id: id.into(),
        from_nick: from.into(),
        to_nick: to.into(),
        body: body.into(),
        created_at,
        deleted_at: None,
    }
}

/// `LOWER(a) = LOWER(b)`.
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A room of the fixture's.
pub fn room(slug: &str, name: &str, description: Option<&str>) -> Room {
    Room {
        slug: slug.into(),
        name: Some(name.into()),
        description: description.map(str::to_owned),
    }
}

impl FixtureCommunityData {
    /// No rooms, no messages, the server at `server_url`.
    pub fn empty(server_url: &str) -> Self {
        FixtureCommunityData {
            server_url: server_url.to_owned(),
            state: Arc::new(Mutex::new(State {
                rooms: Ok(Vec::new()),
                messages: Vec::new(),
                prefs: None,
                prefs_held: false,
                prefs_waiting: Vec::new(),
                admin: false,
                presence: Vec::new(),
                streams: Vec::new(),
                log: Vec::new(),
                send_error: None,
                offline: false,
                next_id: 1,
                dms: Vec::new(),
                dm_streams: Vec::new(),
                dm_send_reply: None,
                dm_list_down: false,
                dm_clock: crate::page::now_ms,
                admin_db: AdminDb::default(),
            })),
        }
    }

    /// Three rooms and a conversation in `#general`, written `now`-relative
    /// (minutes ago).
    pub fn demo_at(now: f64) -> Self {
        let f = FixtureCommunityData::empty("https://chat.example.test");
        let min = 60_000.;
        {
            let mut s = f.state.lock().unwrap();
            s.rooms = Ok(vec![
                room(
                    "general",
                    "#general",
                    Some("Anything Claudius \u{2014} say hi"),
                ),
                room("help", "#help", Some("Stuck? Ask here")),
                room("showcase", "#showcase", Some("Show what you built")),
            ]);
            let mut m = vec![
                msg(
                    "m1",
                    "general",
                    "ada",
                    "Morning! Anyone tried the native app build yet?",
                    now - 50. * min,
                ),
                msg(
                    "m2",
                    "general",
                    "grace",
                    "Yes \u{2014} the community page landed today. Notes at https://claudius.network/notes.",
                    now - 42. * min,
                ),
                msg(
                    "m3",
                    "general",
                    "linus",
                    "Nice. Scrolling feels instant.",
                    now - 20. * min,
                ),
                msg(
                    "m4",
                    "general",
                    "mod-team",
                    "Reminder: be kind, keep it on topic.",
                    now - 9. * min,
                ),
                msg("m5", "general", "ada", "Spam spam spam", now - 5. * min),
                msg(
                    "m6",
                    "general",
                    "linus",
                    "Multi-line works too:\n- one\n- two",
                    now - 30_000.,
                ),
            ];
            m[3].is_admin = true;
            m[4].body.clear();
            m[4].deleted_at = Some(now - 4. * min);
            s.messages = m;
            s.presence = vec!["linus".into(), "ada".into(), "grace".into()];
            let mut d = vec![
                dm(
                    "d1",
                    "grace",
                    "linus",
                    "Saw your post about the native build \u{2014} want to pair on it?",
                    now - 38. * min,
                ),
                dm(
                    "d2",
                    "linus",
                    "grace",
                    "Sure! Tomorrow morning works.",
                    now - 31. * min,
                ),
                dm(
                    "d3",
                    "grace",
                    "linus",
                    "Great. Notes: https://claudius.network/pairing",
                    now - 12. * min,
                ),
                dm("d4", "ada", "linus", "oops, wrong window", now - 7. * min),
            ];
            d[3].body.clear();
            d[3].deleted_at = Some(now - 6. * min);
            s.dms = d;
            let db = &mut s.admin_db;
            db.bans = vec![
                json!({"id": 1, "kind": "nick", "value": "spammer42", "reason": "link spam", "createdAt": now - 90. * min}),
                json!({"id": 2, "kind": "ip", "value": "203.0.113.7", "reason": null, "createdAt": now - 30. * min}),
            ];
            db.next_ban = 2;
            db.words = vec![
                json!({"word": "free crypto", "addedAt": now - 60. * min}),
                json!({"word": "buy followers", "addedAt": now - 10. * min}),
            ];
            let member = |nick: &str,
                          online: bool,
                          count: u64,
                          first: Option<f64>,
                          last: Option<f64>| {
                json!({"nick": nick, "online": online, "messageCount": count, "firstSeen": first, "lastSeen": last})
            };
            db.members = vec![(
                "general".into(),
                vec![
                    member("linus", true, 2, Some(now - 20. * min), Some(now - 30_000.)),
                    member("ada", true, 2, Some(now - 50. * min), Some(now - 5. * min)),
                    member(
                        "mod-team",
                        false,
                        1,
                        Some(now - 9. * min),
                        Some(now - 9. * min),
                    ),
                    member(
                        "grace",
                        false,
                        14,
                        Some(now - 6. * 86_400_000.),
                        Some(now - 3. * 86_400_000.),
                    ),
                    member("lurker", true, 0, None, None),
                ],
            )];
        }
        f
    }

    /// The admin side's data, to set up a test.
    pub fn admin_db(&self, f: impl FnOnce(&mut AdminDb)) -> &Self {
        f(&mut self.state.lock().unwrap().admin_db);
        self
    }

    /// The admin calls made so far: `method path body`.
    pub fn admin_log(&self) -> Vec<String> {
        self.log()
            .into_iter()
            .filter(|(w, _)| w == "admin")
            .map(|(_, d)| d)
            .collect()
    }

    /// A `community_state` frame to every open stream.
    fn push_state(&self, enabled: bool, reason: Option<&str>) {
        let frame = json!({"type": "community_state", "enabled": enabled, "reason": reason});
        let rooms: Vec<String> = self
            .state
            .lock()
            .unwrap()
            .streams
            .iter()
            .map(|(r, _)| r.clone())
            .collect();
        for r in rooms {
            self.push_frame(&r, frame.clone());
        }
    }

    /// The chat server's `/admin<path>` answer.
    fn admin_answer(&self, method: &str, path: &str, body: Option<&Value>) -> AdminAnswer {
        let key = format!("{method} {path}");
        let mut guard = self.state.lock().unwrap();
        let state = &mut *guard;
        let db = &mut state.admin_db;
        let mut push = None;
        if db.rejects.iter().any(|p| p == &key) {
            return AdminAnswer::Rejected;
        }
        if let Some((_, e)) = db.errors.iter().find(|(k, _)| k == &key) {
            return AdminAnswer::Failed(e.clone());
        }
        let parts: Vec<&str> = path
            .split('?')
            .next()
            .unwrap_or_default()
            .trim_start_matches('/')
            .split('/')
            .collect();
        let field = |k: &str| body.and_then(|b| b.get(k)).cloned().unwrap_or(Value::Null);
        let ok = match (method, parts.as_slice()) {
            ("GET", ["bans"]) => json!({ "bans": db.bans }),
            ("POST", ["bans"]) => {
                db.next_ban += 1;
                db.bans.push(json!({
                    "id": db.next_ban, "kind": field("kind"), "value": field("value"),
                    "reason": field("reason"), "createdAt": 0,
                }));
                let purged = if field("purgeMessages") == json!(true) {
                    db.purged
                } else {
                    0
                };
                json!({ "ok": true, "purgedCount": purged })
            }
            ("DELETE", ["bans", id]) => {
                db.bans
                    .retain(|b| !b["id"].as_u64().is_some_and(|n| id.parse() == Ok(n)));
                json!({ "ok": true })
            }
            ("GET", ["banned-words"]) => json!({ "words": db.words }),
            ("POST", ["banned-words"]) => {
                db.words
                    .push(json!({ "word": field("word"), "addedAt": 0 }));
                json!({ "ok": true })
            }
            ("DELETE", ["banned-words", w]) => {
                let w = claudius_core::js_string::decode_uri_component(w).unwrap_or_default();
                db.words.retain(|x| x["word"] != w.as_str());
                json!({ "ok": true })
            }
            ("GET", ["rooms", room, "members"]) => {
                let list = db
                    .members
                    .iter()
                    .find(|(r, _)| r == room)
                    .map(|(_, m)| m.clone())
                    .unwrap_or_default();
                json!({ "members": list })
            }
            ("POST", ["rooms"]) => {
                let r = room(
                    field("slug").as_str().unwrap_or_default(),
                    field("name").as_str().unwrap_or_default(),
                    field("description").as_str(),
                );
                if let Ok(rooms) = state.rooms.as_mut() {
                    rooms.push(r);
                }
                json!({ "ok": true })
            }
            ("POST", ["rooms", _, "clear" | "compact"]) | ("POST", ["messages"]) => {
                json!({ "ok": true })
            }
            ("POST", ["community", which @ ("disable" | "enable")]) => {
                let reason = field("reason").as_str().map(str::to_owned);
                push = Some((*which == "enable", reason));
                json!({ "ok": true })
            }
            _ => return AdminAnswer::Failed("not found".into()),
        };
        drop(guard);
        if let Some((enabled, reason)) = push {
            self.push_state(enabled, reason.as_deref());
        }
        AdminAnswer::Ok(ok)
    }

    /// [`Self::demo_at`] now.
    pub fn demo() -> Self {
        Self::demo_at(crate::page::now_ms())
    }

    fn with(&self, f: impl FnOnce(&mut State)) -> &Self {
        f(&mut self.state.lock().unwrap());
        self
    }

    /// The rooms answer.
    pub fn set_rooms(&self, rooms: Result<Vec<Room>, String>) -> &Self {
        self.with(|s| s.rooms = rooms)
    }

    /// The messages the rooms hold.
    pub fn set_messages(&self, messages: Vec<Message>) -> &Self {
        self.with(|s| s.messages = messages)
    }

    /// What the prefs GET answers.
    pub fn set_prefs(&self, prefs: Option<Prefs>) -> &Self {
        self.with(|s| s.prefs = prefs)
    }

    /// The prefs GET waits while `held` (the page stays on its hydrating
    /// spinner); released, the GETs waiting answer what is set then.
    pub fn hold_prefs(&self, held: bool) -> &Self {
        self.with(|s| {
            s.prefs_held = held;
            if !held {
                for tx in s.prefs_waiting.drain(..) {
                    let _ = tx.send(());
                }
            }
        })
    }

    /// What the admin check answers.
    pub fn set_admin(&self, admin: bool) -> &Self {
        self.with(|s| s.admin = admin)
    }

    /// The presence roster.
    pub fn set_presence(&self, nicks: Vec<String>) -> &Self {
        self.with(|s| s.presence = nicks)
    }

    /// What a send answers (`None`: accepted).
    pub fn set_send_error(&self, e: Option<&str>) -> &Self {
        self.with(|s| s.send_error = e.map(str::to_owned))
    }

    /// Streams stay connecting (no `open`).
    pub fn set_offline(&self, offline: bool) -> &Self {
        self.with(|s| s.offline = offline)
    }

    /// The DMs the server holds.
    pub fn set_dms(&self, dms: Vec<Dm>) -> &Self {
        self.with(|s| s.dms = dms)
    }

    /// What a DM send answers instead of storing it (`None`: stored).
    pub fn set_dm_send_reply(&self, r: Option<DmSent>) -> &Self {
        self.with(|s| s.dm_send_reply = r)
    }

    /// A sent DM's `createdAt` (the server's clock).
    pub fn set_dm_clock(&self, clock: fn() -> f64) -> &Self {
        self.with(|s| s.dm_clock = clock)
    }

    /// The conversation list fails (`None`) when set.
    pub fn set_dm_list_down(&self, down: bool) -> &Self {
        self.with(|s| s.dm_list_down = down)
    }

    /// Sends `msg` to the open DM streams of `nick`.
    pub fn push_dm(&self, nick: &str, msg: StreamMsg) {
        let s = self.state.lock().unwrap();
        for (n, tx) in &s.dm_streams {
            if same(n, nick) {
                let _ = tx.send(msg.clone());
            }
        }
    }

    /// A DM frame (`{type, ...}`) to `nick`'s DM streams.
    pub fn push_dm_frame(&self, nick: &str, frame: Value) {
        self.push_dm(nick, StreamMsg::Message(frame.to_string()));
    }

    /// The DM streams open now (dropped ones pruned): their nicks.
    pub fn open_dm_streams(&self) -> Vec<String> {
        let mut s = self.state.lock().unwrap();
        s.dm_streams.retain(|(_, tx)| !tx.is_closed());
        s.dm_streams.iter().map(|(n, _)| n.clone()).collect()
    }

    /// Sends `msg` to the open streams of `room`.
    pub fn push(&self, room: &str, msg: StreamMsg) {
        let s = self.state.lock().unwrap();
        for (r, tx) in &s.streams {
            if r == room {
                let _ = tx.send(msg.clone());
            }
        }
    }

    /// A frame (`{type, ...}`) to `room`'s streams.
    pub fn push_frame(&self, room: &str, frame: Value) {
        self.push(room, StreamMsg::Message(frame.to_string()));
    }

    /// The streams open now (dropped ones pruned).
    pub fn open_streams(&self) -> Vec<String> {
        let mut s = self.state.lock().unwrap();
        s.streams.retain(|(_, tx)| !tx.is_closed());
        s.streams.iter().map(|(r, _)| r.clone()).collect()
    }

    /// The requests made so far.
    pub fn log(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().log.clone()
    }

    fn note(&self, what: &str, detail: String) {
        self.state.lock().unwrap().log.push((what.into(), detail));
    }
}

impl CommunityData for FixtureCommunityData {
    fn server_url(&self) -> String {
        self.server_url.clone()
    }

    fn prefs(&self) -> BoxFuture<'static, Option<Prefs>> {
        self.note("prefs", String::new());
        let mut s = self.state.lock().unwrap();
        if s.prefs_held {
            let (tx, rx) = futures::channel::oneshot::channel();
            s.prefs_waiting.push(tx);
            let state = self.state.clone();
            return async move {
                let _ = rx.await;
                state.lock().unwrap().prefs.clone()
            }
            .boxed();
        }
        let p = s.prefs.clone();
        async move { p }.boxed()
    }

    fn put_prefs(&self, body: Value) -> BoxFuture<'static, ()> {
        self.note("put_prefs", body.to_string());
        async {}.boxed()
    }

    fn admin_check(&self) -> BoxFuture<'static, bool> {
        self.note("admin_check", String::new());
        let a = self.state.lock().unwrap().admin;
        async move { a }.boxed()
    }

    fn rooms(&self) -> BoxFuture<'static, Result<Vec<Room>, String>> {
        self.note("rooms", String::new());
        let r = self.state.lock().unwrap().rooms.clone();
        async move { r }.boxed()
    }

    fn older(&self, room: &str, before: f64) -> BoxFuture<'static, Result<Vec<Message>, String>> {
        self.note("older", format!("{room} {before}"));
        let s = self.state.lock().unwrap();
        let mut page: Vec<Message> = s
            .messages
            .iter()
            .filter(|m| m.room_slug == room && m.created_at < before)
            .cloned()
            .collect();
        let skip = page.len().saturating_sub(50);
        page.drain(..skip);
        async move { Ok(page) }.boxed()
    }

    fn send(&self, room: &str, nick: &str, body: &str) -> BoxFuture<'static, Result<(), String>> {
        self.note("send", format!("{room} {nick} {body}"));
        let mut s = self.state.lock().unwrap();
        if let Some(e) = s.send_error.clone() {
            return async move { Err(e) }.boxed();
        }
        let id = format!("sent-{}", s.next_id);
        s.next_id += 1;
        let m = Message {
            id,
            room_slug: room.into(),
            nick: nick.into(),
            body: body.into(),
            is_admin: false,
            created_at: crate::page::now_ms(),
            deleted_at: None,
        };
        s.messages.push(m.clone());
        let frame = json!({ "type": "message", "message": m.to_json() }).to_string();
        for (r, tx) in &s.streams {
            if r == room {
                let _ = tx.send(StreamMsg::Message(frame.clone()));
            }
        }
        async { Ok(()) }.boxed()
    }

    fn stream(&self, room: &str, nick: Option<&str>) -> BoxStream<'static, StreamMsg> {
        self.note("stream", format!("{room} {}", nick.unwrap_or("")));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut s = self.state.lock().unwrap();
        if !s.offline {
            let _ = tx.send(StreamMsg::Open);
            let messages: Vec<Value> = s
                .messages
                .iter()
                .filter(|m| m.room_slug == room)
                .map(Message::to_json)
                .collect();
            let replay = json!({
                "type": "replay",
                "roomSlug": room,
                "messages": messages,
                "pinnedMessageId": null,
            });
            let _ = tx.send(StreamMsg::Message(replay.to_string()));
        }
        s.streams.push((room.to_owned(), tx));
        let mut rx = rx;
        futures::stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed()
    }

    fn presence(&self, room: &str) -> BoxFuture<'static, Option<Vec<String>>> {
        self.note("presence", room.to_owned());
        let p = self.state.lock().unwrap().presence.clone();
        async move { Some(p) }.boxed()
    }

    fn admin(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> BoxFuture<'static, AdminReply> {
        self.note(
            "admin",
            format!(
                "{method} {path} {}",
                body.map(|b| b.to_string()).unwrap_or_default()
            ),
        );
        let key = format!("{method} {path}");
        let state = self.state.lock().unwrap();
        let error = state.admin_db.errors.iter().find(|(k, _)| *k == key);
        let reply = error.map_or(AdminReply::Ok, |(_, e)| AdminReply::Failed(e.clone()));
        async { reply }.boxed()
    }

    fn admin_data(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> BoxFuture<'static, AdminAnswer> {
        self.note(
            "admin",
            format!(
                "{method} {path} {}",
                body.as_ref().map(|b| b.to_string()).unwrap_or_default()
            ),
        );
        let answer = self.admin_answer(method, path, body.as_ref());
        async move { answer }.boxed()
    }

    fn dm_conversations(&self, nick: &str) -> BoxFuture<'static, Option<Vec<ConversationSummary>>> {
        self.note("dm_conversations", nick.to_owned());
        let s = self.state.lock().unwrap();
        if s.dm_list_down {
            return async { None }.boxed();
        }
        // `listConversationsFor`: one row per peer (its latest DM, the later
        // insert on a tie), newest first.
        let mut rows: Vec<(usize, ConversationSummary)> = Vec::new();
        for (i, m) in s.dms.iter().enumerate() {
            if !same(&m.from_nick, nick) && !same(&m.to_nick, nick) {
                continue;
            }
            let peer = if same(&m.from_nick, nick) {
                &m.to_nick
            } else {
                &m.from_nick
            };
            let row = ConversationSummary {
                peer_nick: peer.clone(),
                last_message: m.clone(),
            };
            match rows.iter_mut().find(|(_, r)| same(&r.peer_nick, peer)) {
                Some(r) if m.created_at >= r.1.last_message.created_at => *r = (i, row),
                Some(_) => {}
                None => rows.push((i, row)),
            }
        }
        rows.sort_by(|(ia, a), (ib, b)| {
            b.last_message
                .created_at
                .total_cmp(&a.last_message.created_at)
                .then(ib.cmp(ia))
        });
        let list = rows.into_iter().map(|(_, r)| r).collect();
        async move { Some(list) }.boxed()
    }

    fn dm_older(
        &self,
        nick: &str,
        peer: &str,
        before: f64,
    ) -> BoxFuture<'static, Result<Vec<Dm>, String>> {
        self.note("dm_older", format!("{nick} {peer} {before}"));
        let s = self.state.lock().unwrap();
        let mut page: Vec<Dm> = s
            .dms
            .iter()
            .filter(|m| {
                m.created_at < before
                    && ((same(&m.from_nick, nick) && same(&m.to_nick, peer))
                        || (same(&m.from_nick, peer) && same(&m.to_nick, nick)))
            })
            .cloned()
            .collect();
        let skip = page.len().saturating_sub(50);
        page.drain(..skip);
        async move { Ok(page) }.boxed()
    }

    fn dm_send(&self, from: &str, to: &str, body: &str) -> BoxFuture<'static, DmSent> {
        self.note("dm_send", format!("{from} {to} {body}"));
        let mut s = self.state.lock().unwrap();
        if let Some(r) = s.dm_send_reply.clone() {
            return async move { r }.boxed();
        }
        let id = format!("dm-sent-{}", s.next_id);
        s.next_id += 1;
        let m = dm(&id, from, to, body, (s.dm_clock)());
        s.dms.push(m.clone());
        let frame = json!({ "type": "dm", "message": m.to_json() }).to_string();
        for (n, tx) in &s.dm_streams {
            if same(n, from) || same(n, to) {
                let _ = tx.send(StreamMsg::Message(frame.clone()));
            }
        }
        async { DmSent::Ok }.boxed()
    }

    fn dm_stream(&self, nick: &str) -> BoxStream<'static, StreamMsg> {
        self.note("dm_stream", nick.to_owned());
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut s = self.state.lock().unwrap();
        if !s.offline {
            let _ = tx.send(StreamMsg::Open);
        }
        s.dm_streams.push((nick.to_owned(), tx));
        let mut rx = rx;
        futures::stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed()
    }
}
