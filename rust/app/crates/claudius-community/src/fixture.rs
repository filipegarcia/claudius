//! [`FixtureCommunityData`]: the page's data from memory, for the view
//! tests, the screenshots and the app without an engine. Rooms and
//! messages live in a `Mutex`; a stream opens with a `replay` of its room
//! and then carries what [`FixtureCommunityData::push`] and a send add; the
//! prefs and the admin check answer what was set.

use std::sync::{Arc, Mutex};

use futures::future::{BoxFuture, FutureExt as _};
use futures::stream::{BoxStream, StreamExt as _};
use serde_json::{Value, json};

use crate::data::CommunityData;
use crate::page::{AdminReply, StreamMsg};
use crate::types::{Message, Prefs, Room};

struct State {
    rooms: Result<Vec<Room>, String>,
    messages: Vec<Message>,
    prefs: Option<Prefs>,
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
                admin: false,
                presence: Vec::new(),
                streams: Vec::new(),
                log: Vec::new(),
                send_error: None,
                offline: false,
                next_id: 1,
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
        }
        f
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
        let p = self.state.lock().unwrap().prefs.clone();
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
        async { AdminReply::Ok }.boxed()
    }
}
