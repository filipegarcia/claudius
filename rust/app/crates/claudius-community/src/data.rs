//! What the Community page reads and sends, as the [`CommunityData`]
//! trait. Two servers: the app's own routes (through the app's
//! [`Transport`]) and the chat server (`getCommunityServerUrl()`), which the
//! React page reaches straight from the browser, every URL carrying
//! `?client=` (`withCommunityClientParam`).
//!
//! | Method | Request | TS |
//! |---|---|---|
//! | [`CommunityData::prefs`] | `GET /api/community/prefs` | both hooks' hydration |
//! | [`CommunityData::put_prefs`] | `PUT /api/community/prefs` | `writeServer`, `setNick` |
//! | [`CommunityData::admin_check`] | `GET /api/community/admin/check` | use-community.ts:169 |
//! | [`CommunityData::rooms`] | `GET <server>/rooms` | :279 |
//! | [`CommunityData::older`] | `GET <server>/rooms/<room>/messages?before=&limit=50` | `loadOlder` |
//! | [`CommunityData::send`] | `POST <server>/rooms/<room>/messages` | `send` |
//! | [`CommunityData::stream`] | `EventSource(<server>/rooms/<room>/stream[?nick=])` | :480 |
//! | [`CommunityData::presence`] | `GET /api/community/admin/rooms/<room>/presence` | :527 |
//! | [`CommunityData::admin`] | `/api/community/admin<path>` | `adminCall` |
//! | [`CommunityData::admin_data`] | `/api/community/admin<path>` | `adminCall` with its `data` (the AdminPanel) |
//! | [`CommunityData::dm_conversations`] | `GET <server>/dms/conversations?for=` | use-dms.ts:140 |
//! | [`CommunityData::dm_older`] | `GET <server>/dms/conversation?for=&with=&before=&limit=50` | use-dms.ts `loadOlder` |
//! | [`CommunityData::dm_send`] | `POST <server>/dms` | `sendDm` |
//! | [`CommunityData::dm_stream`] | `EventSource(<server>/dms/stream?for=)` | use-dms.ts:294 |
//!
//! [`TransportCommunityData`] sends the app's through its [`Transport`] and
//! the chat server's through [`ChatHttp`] (reqwest on rustls, so the
//! canonical `https://` server works), its event stream being
//! `claudius-transport`'s browser `EventSource` (reconnects after 3 s, as
//! Chromium's).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use bytes::Bytes;
use claudius_agent::js;
use claudius_transport::{
    EventSourceEvent, EventSourceOptions, ReadyState, Request, Response, StreamResponse, Transport,
    TransportError,
};
use futures::StreamExt as _;
use futures::future::{BoxFuture, FutureExt as _};
use futures::stream::BoxStream;
use serde_json::{Value, json};

use crate::admin::AdminAnswer;
use crate::dms::{self, ConversationSummary, Dm, DmSent, conversations_of, dms_of};
use crate::page::{AdminReply, StreamMsg, encode};
use crate::types::{Message, Prefs, Room, messages_of, prefs_of, rooms_of};

/// The page's requests (see the module docs).
pub trait CommunityData: Send + Sync + 'static {
    /// `getCommunityServerUrl()`: `""` when the community is off.
    fn server_url(&self) -> String;
    /// The prefs, or none when the answer isn't ok or anything failed.
    fn prefs(&self) -> BoxFuture<'static, Option<Prefs>>;
    /// Best effort: the answer is ignored.
    fn put_prefs(&self, body: Value) -> BoxFuture<'static, ()>;
    /// `!!d.configured`, false on any failure.
    fn admin_check(&self) -> BoxFuture<'static, bool>;
    /// The rooms, or the hook's `roomsError`.
    fn rooms(&self) -> BoxFuture<'static, Result<Vec<Room>, String>>;
    /// One page before `before`, or `loadOlder`'s error.
    fn older(&self, room: &str, before: f64) -> BoxFuture<'static, Result<Vec<Message>, String>>;
    /// Posted, or `send`'s error.
    fn send(&self, room: &str, nick: &str, body: &str) -> BoxFuture<'static, Result<(), String>>;
    /// The room's event stream: its events until it fails for good.
    /// Dropping it closes the connection.
    fn stream(&self, room: &str, nick: Option<&str>) -> BoxStream<'static, StreamMsg>;
    /// The presence answer's `nicks`.
    fn presence(&self, room: &str) -> BoxFuture<'static, Option<Vec<String>>>;
    /// `adminCall(method, path, body)`.
    fn admin(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> BoxFuture<'static, AdminReply>;
    /// `adminCall(method, path, body)` with the answer's data (the
    /// AdminPanel's lists and the ban's `purgedCount`). By default
    /// [`CommunityData::admin`]'s answer with `{}` for data.
    fn admin_data(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> BoxFuture<'static, AdminAnswer> {
        let f = self.admin(method, path, body);
        async move {
            match f.await {
                AdminReply::Ok => AdminAnswer::Ok(json!({})),
                AdminReply::Failed(e) => AdminAnswer::Failed(e),
                AdminReply::Rejected => AdminAnswer::Rejected,
            }
        }
        .boxed()
    }
    /// The DM conversation list, or none (not ok, not JSON, failed: the
    /// list stays as it is).
    fn dm_conversations(&self, nick: &str) -> BoxFuture<'static, Option<Vec<ConversationSummary>>>;
    /// One thread page before `before`, or `loadOlder`'s error.
    fn dm_older(
        &self,
        nick: &str,
        peer: &str,
        before: f64,
    ) -> BoxFuture<'static, Result<Vec<Dm>, String>>;
    /// `sendDm(to, body)` from `from`.
    fn dm_send(&self, from: &str, to: &str, body: &str) -> BoxFuture<'static, DmSent>;
    /// The nick's DM stream, as [`CommunityData::stream`].
    fn dm_stream(&self, nick: &str) -> BoxStream<'static, StreamMsg>;
}

/// `getCommunityClient()` for the native app, which is the desktop app
/// (`isElectron()`): `claudius/electron-<platform>:<CLAUDIUS_VERSION>`.
pub fn native_client() -> String {
    claudius_core::community::community_client(
        Some("1"),
        claudius_core::tcc_protected::platform(),
        claudius_core::community::claudius_version(),
    )
}

/// `getCommunityServerUrl()`: next.config.ts's `env` value (the process's
/// `NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL`, else the canonical server), its
/// trailing slashes dropped.
pub fn configured_server_url() -> String {
    claudius_core::community::server_base(&claudius_core::community::chat_server_url()).to_owned()
}

/// Every request the trait's methods send.
pub mod request {
    use super::*;

    /// `/api/community/prefs`.
    pub const PREFS: &str = "/api/community/prefs";
    /// `/api/community/admin/check`.
    pub const ADMIN_CHECK: &str = "/api/community/admin/check";

    pub fn prefs() -> Request {
        Request::get(PREFS)
    }

    /// `PUT` with `Content-Type: application/json`.
    pub fn put_prefs(body: &Value) -> Request {
        Request::new("PUT", PREFS)
            .header("Content-Type", "application/json")
            .body(js::stringify(body))
    }

    pub fn admin_check() -> Request {
        Request::get(ADMIN_CHECK)
    }

    /// `` withCommunityClientParam(`${SERVER_URL}/rooms`) ``.
    pub fn rooms_url(server: &str, client: &str) -> String {
        claudius_core::community::with_client_param(&format!("{server}/rooms"), client)
    }

    /// `` `${SERVER}/rooms/${enc(room)}/messages?before=${enc(String(oldest))}&limit=50` ``.
    pub fn older_url(server: &str, room: &str, before: f64, client: &str) -> String {
        claudius_core::community::with_client_param(
            &format!(
                "{server}/rooms/{}/messages?before={}&limit=50",
                encode(room),
                encode(&js::number_to_string(before))
            ),
            client,
        )
    }

    /// `` `${SERVER}/rooms/${enc(room)}/messages` ``.
    pub fn send_url(server: &str, room: &str, client: &str) -> String {
        claudius_core::community::with_client_param(
            &format!("{server}/rooms/{}/messages", encode(room)),
            client,
        )
    }

    /// `JSON.stringify({ nick, body })`.
    pub fn send_body(nick: &str, body: &str) -> String {
        js::stringify(&json!({ "nick": nick, "body": body }))
    }

    /// `` `${SERVER}/rooms/${enc(room)}/stream${nick ? `?nick=${enc(nick)}` : ""}` ``.
    pub fn stream_url(server: &str, room: &str, nick: Option<&str>, client: &str) -> String {
        let nick = match nick.filter(|n| !n.is_empty()) {
            Some(n) => format!("?nick={}", encode(n)),
            None => String::new(),
        };
        claudius_core::community::with_client_param(
            &format!("{server}/rooms/{}/stream{nick}", encode(room)),
            client,
        )
    }

    /// `` `/api/community/admin/rooms/${enc(room)}/presence` ``.
    pub fn presence(room: &str) -> Request {
        Request::get(format!(
            "/api/community/admin/rooms/{}/presence",
            encode(room)
        ))
    }

    /// `fetch(\`/api/community/admin${path}\`, { method, headers, body })`:
    /// the JSON header only with a body.
    pub fn admin(method: &str, path: &str, body: Option<&Value>) -> Request {
        let req = Request::new(method, format!("/api/community/admin{path}"));
        match body {
            Some(b) => req
                .header("Content-Type", "application/json")
                .body(js::stringify(b)),
            None => req,
        }
    }
}

/// `await res.json()`: one leading BOM dropped, then `JSON.parse`.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    js::json_parse(text.strip_prefix('\u{feff}').unwrap_or(&text))
}

/// `err.message` of a rejected fetch (`Failed to fetch`).
pub fn rejection_message(e: &TransportError) -> String {
    let t = e.page_text();
    t.strip_prefix("TypeError: ").unwrap_or(t).to_owned()
}

/// The prefs GET as the hooks read it: none unless ok and JSON.
pub fn read_prefs(res: &Response) -> Option<Prefs> {
    if !res.ok() {
        return None;
    }
    res_json(res).ok().map(|v| prefs_of(&v))
}

/// `r.ok ? r.json() : { configured: false }`, then `!!d.configured`.
pub fn read_admin_check(res: &Response) -> bool {
    res.ok()
        && res_json(res)
            .ok()
            .and_then(|v| v.get("configured").map(js::truthy))
            .unwrap_or(false)
}

/// `/rooms` (:282): `HTTP <status>` unless ok, then `data.rooms`.
pub fn read_rooms(res: &Response) -> Result<Vec<Room>, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    Ok(rooms_of(&res_json(res)?))
}

/// `j.error ?? \`HTTP ${r.status}\`` of a non-ok answer (a body that
/// isn't JSON is `{}`).
pub fn error_of(res: &Response) -> String {
    let j = res_json(res).unwrap_or(Value::Null);
    match j.get("error") {
        None | Some(Value::Null) => format!("HTTP {}", res.status),
        e => js::to_string(e),
    }
}

/// `loadOlder`'s read (:591): the error of a non-ok answer, else
/// `data.messages` (a missing array is the `TypeError` its `.length`
/// throws).
pub fn read_older(res: &Response) -> Result<Vec<Message>, String> {
    if !res.ok() {
        return Err(error_of(res));
    }
    let v = res_json(res)?;
    match v.get("messages") {
        Some(Value::Array(_)) => Ok(messages_of(v.get("messages"))),
        _ => Err("Cannot read properties of undefined (reading 'length')".into()),
    }
}

/// `send`'s read (:562).
pub fn read_send(res: &Response) -> Result<(), String> {
    if res.ok() { Ok(()) } else { Err(error_of(res)) }
}

/// The presence answer: `data.nicks` when an array (each `String()`ed).
pub fn read_presence(res: &Response) -> Option<Vec<String>> {
    if !res.ok() {
        return None;
    }
    let v = res_json(res).ok()?;
    let a = v.get("nicks")?.as_array()?;
    Some(a.iter().map(|n| js::to_string(Some(n))).collect())
}

/// `adminCall`'s read (:679).
pub fn read_admin(res: &Response) -> AdminReply {
    if res.ok() {
        AdminReply::Ok
    } else {
        AdminReply::Failed(error_of(res))
    }
}

/// `adminCall`'s read with its data: `r.json().catch(() => ({}))`, then
/// `{ ok: true, data: j }` or the error.
pub fn read_admin_data(res: &Response) -> AdminAnswer {
    if res.ok() {
        AdminAnswer::Ok(res_json(res).unwrap_or_else(|_| json!({})))
    } else {
        AdminAnswer::Failed(error_of(res))
    }
}

/// The DM list's read (use-dms.ts:146): nothing unless ok and JSON, then
/// [`conversations_of`].
pub fn read_dm_conversations(res: &Response) -> Option<Vec<ConversationSummary>> {
    if !res.ok() {
        return None;
    }
    conversations_of(&res_json(res).ok()?)
}

/// The DM `loadOlder`'s read (use-dms.ts:231): the error of a non-ok
/// answer, else `data.messages` (a missing array is the `TypeError` its
/// `.length` throws).
pub fn read_dm_older(res: &Response) -> Result<Vec<Dm>, String> {
    if !res.ok() {
        return Err(error_of(res));
    }
    let v = res_json(res)?;
    match v.get("messages") {
        Some(Value::Array(_)) => Ok(dms_of(v.get("messages"))),
        _ => Err("Cannot read properties of undefined (reading 'length')".into()),
    }
}

/// `sendDm`'s read (use-dms.ts:351).
pub fn read_dm_send(res: &Response) -> DmSent {
    if res.ok() {
        DmSent::Ok
    } else {
        DmSent::Failed(error_of(res))
    }
}

/// The chat server over HTTP(S): a [`Transport`] whose requests carry
/// absolute URLs, so `claudius-transport`'s `EventSource` runs over it.
/// reqwest on rustls (ring) with the OS trust store; no proxy.
#[derive(Clone)]
pub struct ChatHttp {
    /// Made by the first request, on its thread: reading the system's
    /// certificates would hold the app's start (GP29).
    client: Arc<OnceLock<Option<reqwest::Client>>>,
}

/// The clients made in this process.
#[doc(hidden)]
pub static CLIENTS_BUILT: AtomicUsize = AtomicUsize::new(0);

impl Default for ChatHttp {
    fn default() -> Self {
        ChatHttp::new()
    }
}

impl ChatHttp {
    pub fn new() -> ChatHttp {
        ChatHttp {
            client: Arc::default(),
        }
    }

    fn build() -> Option<reqwest::Client> {
        CLIENTS_BUILT.fetch_add(1, Ordering::Relaxed);
        // reqwest is built without a default crypto provider; another one
        // installed first is fine too.
        let _ = rustls::crypto::ring::default_provider().install_default();
        reqwest::Client::builder()
            .no_proxy()
            .referer(false)
            .build()
            .ok()
    }
}

#[async_trait]
impl Transport for ChatHttp {
    async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
        let client = self
            .client
            .get_or_init(ChatHttp::build)
            .as_ref()
            .ok_or_else(|| TransportError::Network("no client".into()))?;
        let method = reqwest::Method::from_bytes(req.method.as_bytes())
            .map_err(|e| TransportError::Invalid(e.to_string()))?;
        let mut rb = client.request(method, &req.url);
        for (k, v) in &req.headers {
            rb = rb.header(k.as_str(), v.as_str());
        }
        if let Some(b) = req.body {
            rb = rb.body(b);
        }
        let res = rb
            .send()
            .await
            .map_err(|e| TransportError::Network(e.to_string()))?;
        let status = res.status().as_u16();
        let headers = res.headers().clone();
        let body = futures::stream::unfold(Some(res), |res| async move {
            let mut res = res?;
            match res.chunk().await {
                Ok(Some(b)) => Some((Ok::<Bytes, TransportError>(b), Some(res))),
                Ok(None) => None,
                Err(e) => Some((Err(TransportError::Body(e.to_string())), None)),
            }
        });
        Ok(StreamResponse {
            status,
            headers,
            body: Box::pin(body),
        })
    }

    fn shared(&self) -> Arc<dyn Transport> {
        Arc::new(self.clone())
    }
}

/// [`CommunityData`] over the app's [`Transport`] and the chat server at
/// `server_url`. Every future and the stream's connection run on `rt`.
pub struct TransportCommunityData {
    app: Arc<dyn Transport>,
    chat: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
    server_url: String,
    client: String,
}

impl TransportCommunityData {
    /// Over `app`, the chat server at `server_url` (normalized as
    /// `getCommunityServerUrl` does), the native app's client id.
    pub fn new(app: Arc<dyn Transport>, rt: tokio::runtime::Handle, server_url: &str) -> Self {
        TransportCommunityData {
            app,
            chat: Arc::new(ChatHttp::new()),
            rt,
            server_url: claudius_core::community::server_base(server_url).to_owned(),
            client: native_client(),
        }
    }

    /// The `?client=` id it sends.
    pub fn client(&self) -> &str {
        &self.client
    }

    fn fetch<T: Send + 'static>(
        &self,
        on: &Arc<dyn Transport>,
        req: Request,
        read: impl FnOnce(Result<Response, TransportError>) -> T + Send + 'static,
    ) -> BoxFuture<'static, Option<T>> {
        let t = on.clone();
        let task = self.rt.spawn(async move { read(t.fetch(req).await) });
        async move { task.await.ok() }.boxed()
    }
}

impl CommunityData for TransportCommunityData {
    fn server_url(&self) -> String {
        self.server_url.clone()
    }

    fn prefs(&self) -> BoxFuture<'static, Option<Prefs>> {
        let f = self.fetch(&self.app, request::prefs(), |r| {
            r.ok().and_then(|res| read_prefs(&res))
        });
        async move { f.await.flatten() }.boxed()
    }

    fn put_prefs(&self, body: Value) -> BoxFuture<'static, ()> {
        let f = self.fetch(&self.app, request::put_prefs(&body), |_| ());
        async move {
            f.await;
        }
        .boxed()
    }

    fn admin_check(&self) -> BoxFuture<'static, bool> {
        let f = self.fetch(&self.app, request::admin_check(), |r| {
            r.ok().is_some_and(|res| read_admin_check(&res))
        });
        async move { f.await.unwrap_or(false) }.boxed()
    }

    fn rooms(&self) -> BoxFuture<'static, Result<Vec<Room>, String>> {
        let req = Request::get(request::rooms_url(&self.server_url, &self.client));
        let f = self.fetch(&self.chat, req, |r| match r {
            Ok(res) => read_rooms(&res),
            Err(e) => Err(rejection_message(&e)),
        });
        async move { f.await.unwrap_or_else(|| Err("aborted".into())) }.boxed()
    }

    fn older(&self, room: &str, before: f64) -> BoxFuture<'static, Result<Vec<Message>, String>> {
        let req = Request::get(request::older_url(
            &self.server_url,
            room,
            before,
            &self.client,
        ));
        let f = self.fetch(&self.chat, req, |r| match r {
            Ok(res) => read_older(&res),
            Err(e) => Err(rejection_message(&e)),
        });
        async move { f.await.unwrap_or_else(|| Err("aborted".into())) }.boxed()
    }

    fn send(&self, room: &str, nick: &str, body: &str) -> BoxFuture<'static, Result<(), String>> {
        let req = Request::post(request::send_url(&self.server_url, room, &self.client))
            .header("Content-Type", "application/json")
            .body(request::send_body(nick, body));
        let f = self.fetch(&self.chat, req, |r| match r {
            Ok(res) => read_send(&res),
            Err(e) => Err(rejection_message(&e)),
        });
        async move { f.await.unwrap_or_else(|| Err("aborted".into())) }.boxed()
    }

    fn stream(&self, room: &str, nick: Option<&str>) -> BoxStream<'static, StreamMsg> {
        let url = request::stream_url(&self.server_url, room, nick, &self.client);
        stream_over(&self.chat, &self.rt, url)
    }

    fn presence(&self, room: &str) -> BoxFuture<'static, Option<Vec<String>>> {
        let f = self.fetch(&self.app, request::presence(room), |r| {
            r.ok().and_then(|res| read_presence(&res))
        });
        async move { f.await.flatten() }.boxed()
    }

    fn admin(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> BoxFuture<'static, AdminReply> {
        let f = self.fetch(
            &self.app,
            request::admin(method, path, body.as_ref()),
            |r| match r {
                Ok(res) => read_admin(&res),
                Err(_) => AdminReply::Rejected,
            },
        );
        async move { f.await.unwrap_or(AdminReply::Rejected) }.boxed()
    }

    fn admin_data(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> BoxFuture<'static, AdminAnswer> {
        let f = self.fetch(
            &self.app,
            request::admin(method, path, body.as_ref()),
            |r| match r {
                Ok(res) => read_admin_data(&res),
                Err(_) => AdminAnswer::Rejected,
            },
        );
        async move { f.await.unwrap_or(AdminAnswer::Rejected) }.boxed()
    }

    fn dm_conversations(&self, nick: &str) -> BoxFuture<'static, Option<Vec<ConversationSummary>>> {
        let req = Request::get(dms::url::conversations(
            &self.server_url,
            nick,
            &self.client,
        ));
        let f = self.fetch(&self.chat, req, |r| {
            r.ok().and_then(|res| read_dm_conversations(&res))
        });
        async move { f.await.flatten() }.boxed()
    }

    fn dm_older(
        &self,
        nick: &str,
        peer: &str,
        before: f64,
    ) -> BoxFuture<'static, Result<Vec<Dm>, String>> {
        let req = Request::get(dms::url::conversation(
            &self.server_url,
            nick,
            peer,
            before,
            &self.client,
        ));
        let f = self.fetch(&self.chat, req, |r| match r {
            Ok(res) => read_dm_older(&res),
            Err(e) => Err(rejection_message(&e)),
        });
        async move { f.await.unwrap_or_else(|| Err("aborted".into())) }.boxed()
    }

    fn dm_send(&self, from: &str, to: &str, body: &str) -> BoxFuture<'static, DmSent> {
        let req = Request::post(dms::url::send(&self.server_url, &self.client))
            .header("Content-Type", "application/json")
            .body(dms::url::send_body(from, to, body));
        let f = self.fetch(&self.chat, req, |r| match r {
            Ok(res) => read_dm_send(&res),
            Err(_) => DmSent::Rejected,
        });
        async move { f.await.unwrap_or(DmSent::Rejected) }.boxed()
    }

    fn dm_stream(&self, nick: &str) -> BoxStream<'static, StreamMsg> {
        let url = dms::url::stream(&self.server_url, nick, &self.client);
        stream_over(&self.chat, &self.rt, url)
    }
}

/// `new EventSource(url)` over `transport` on `rt`, as the hook's three
/// handlers see it: an `error` the browser reconnects after is passed on
/// and the stream goes on; one that fails the connection ends it.
pub fn stream_over(
    transport: &Arc<dyn Transport>,
    rt: &tokio::runtime::Handle,
    url: String,
) -> BoxStream<'static, StreamMsg> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let t = transport.clone();
    rt.spawn(async move {
        let mut es = claudius_transport::EventSource::open(t, url, EventSourceOptions::default());
        loop {
            // Dropping the stream closes the connection at once.
            let ev = tokio::select! {
                ev = es.recv() => ev,
                _ = tx.closed() => None,
            };
            let Some(ev) = ev else { break };
            let (msg, last) = match ev {
                EventSourceEvent::Open => (StreamMsg::Open, false),
                EventSourceEvent::Message {
                    data, event_type, ..
                } if event_type == "message" => (StreamMsg::Message(data), false),
                EventSourceEvent::Message { .. } => continue,
                EventSourceEvent::Error { ready_state } => {
                    (StreamMsg::Error, ready_state == ReadyState::Closed)
                }
            };
            if tx.send(msg).is_err() || last {
                break;
            }
        }
        es.close();
    });
    tokio_stream_from(rx)
}

fn tokio_stream_from(
    mut rx: tokio::sync::mpsc::UnboundedReceiver<StreamMsg>,
) -> BoxStream<'static, StreamMsg> {
    futures::stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed()
}
