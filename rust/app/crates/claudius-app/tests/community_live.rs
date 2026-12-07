//! The Community page (U16a) in the shell, over the engine in this process
//! (a temporary HOME and config dir, the fake CLI, the updater off) and a
//! fake chat server started here on 127.0.0.1 (rooms, history, the event
//! stream, posting; never the real one): the consent prompt, "Connect"
//! writing `communityConsent` into the user settings, the rooms and the
//! replay over the stream, the nickname written as `communityNick` and the
//! stream reopened under it, a post coming back through the stream, a
//! stream drop and its reconnect, and "Disconnect" writing the opt-out.
//! The direct messages (U16b) over the fake server's `/dms` endpoints: the
//! conversation list, a thread's first page, a send echoed through the
//! per-nick DM stream, an incoming DM, the New DM modal's server error and
//! a sent first message opening its thread, the open peer in the store.
//! Every chat-server URL carries the `?client=` id. macOS (the CoreText
//! text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_community::page::CommunityPage;
use claudius_community::{CommunityData, TransportCommunityData};
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

// ---- the fake chat server -------------------------------------------------------

#[derive(Default)]
struct Chat {
    /// `(method, path?query, body)` of every request.
    log: Vec<(String, String, String)>,
    messages: Vec<Value>,
    streams: Vec<(String, mpsc::UnboundedSender<String>)>,
    next: u64,
    /// The DMs, in insertion order.
    dms: Vec<Value>,
    /// The DM streams: nick and sender.
    dm_streams: Vec<(String, mpsc::UnboundedSender<String>)>,
}

/// A query parameter as sent (the nicks need no decoding).
fn query(target: &str, key: &str) -> Option<String> {
    let q = target.split_once('?')?.1;
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| v.to_owned())
    })
}

/// `LOWER(a) = LOWER(b)` over JSON strings.
fn same(a: &Value, b: &str) -> bool {
    a.as_str()
        .is_some_and(|a| a.to_lowercase() == b.to_lowercase())
}

#[derive(Clone)]
struct FakeChat {
    url: String,
    chat: Arc<Mutex<Chat>>,
}

impl FakeChat {
    async fn start() -> FakeChat {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let chat = Arc::new(Mutex::new(Chat::default()));
        {
            let mut c = chat.lock().unwrap();
            for (i, (nick, body)) in [("grace", "Welcome to #general"), ("linus", "hi all")]
                .into_iter()
                .enumerate()
            {
                c.messages.push(json!({
                    "id": format!("seed-{i}"), "roomSlug": "general", "nick": nick,
                    "body": body, "isAdmin": false,
                    "createdAt": 1_700_000_000_000u64 + i as u64 * 1000, "deletedAt": null,
                }));
            }
            c.dms.push(json!({
                "id": "dm-seed", "fromNick": "grace", "toNick": "ada-lovelace",
                "body": "Welcome! Ping me with questions.",
                "createdAt": 1_700_000_005_000u64, "deletedAt": null,
            }));
        }
        let fake = FakeChat { url, chat };
        let f = fake.clone();
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    return;
                };
                let f = f.clone();
                tokio::spawn(async move { f.serve(sock).await });
            }
        });
        fake
    }

    fn log(&self) -> Vec<(String, String, String)> {
        self.chat.lock().unwrap().log.clone()
    }

    fn requests(&self, method: &str, prefix: &str) -> Vec<(String, String)> {
        self.log()
            .into_iter()
            .filter(|(m, p, _)| m == method && p.starts_with(prefix))
            .map(|(_, p, b)| (p, b))
            .collect()
    }

    /// Ends every open stream (the server restarting).
    fn drop_streams(&self) {
        self.chat.lock().unwrap().streams.clear();
    }

    /// A message stored without a frame (posted while the stream was down).
    fn store(&self, room: &str, nick: &str, body: &str) {
        let mut c = self.chat.lock().unwrap();
        c.next += 1;
        let (id, at) = (format!("live-{}", c.next), 1_800_000_000_000u64 + c.next);
        c.messages.push(json!({
            "id": id, "roomSlug": room, "nick": nick, "body": body, "isAdmin": false,
            "createdAt": at, "deletedAt": null,
        }));
    }

    /// A DM from `from` to `to`, stored and sent to both nicks' streams.
    fn post_dm(&self, from: &str, to: &str, body: &str) -> Value {
        let mut c = self.chat.lock().unwrap();
        c.next += 1;
        let msg = json!({
            "id": format!("dm-live-{}", c.next), "fromNick": from, "toNick": to,
            // In the past, so a thread's first page (`before` now) has it.
            "body": body, "createdAt": 1_700_000_100_000u64 + c.next, "deletedAt": null,
        });
        c.dms.push(msg.clone());
        let frame = json!({"type": "dm", "message": msg}).to_string();
        c.dm_streams.retain(|(n, tx)| {
            let to_them = n.eq_ignore_ascii_case(from) || n.eq_ignore_ascii_case(to);
            !to_them || tx.send(frame.clone()).is_ok()
        });
        msg
    }

    /// `listConversationsFor(nick)`: each peer's latest DM, newest first.
    fn conversations(&self, nick: &str) -> Value {
        let c = self.chat.lock().unwrap();
        let mut rows: Vec<(String, Value)> = Vec::new();
        for m in c.dms.iter().rev() {
            let peer = if same(&m["fromNick"], nick) {
                &m["toNick"]
            } else if same(&m["toNick"], nick) {
                &m["fromNick"]
            } else {
                continue;
            };
            let peer = peer.as_str().unwrap_or_default().to_owned();
            if !rows.iter().any(|(p, _)| p.eq_ignore_ascii_case(&peer)) {
                rows.push((peer, m.clone()));
            }
        }
        rows.sort_by_key(|(_, m)| std::cmp::Reverse(m["createdAt"].as_u64()));
        let list: Vec<Value> = rows
            .into_iter()
            .map(|(p, m)| json!({"peerNick": p, "lastMessage": m}))
            .collect();
        json!({ "conversations": list })
    }

    /// `conversationBefore`: the last `limit` before `before`, oldest first.
    fn conversation(&self, nick: &str, peer: &str, before: f64, limit: usize) -> Value {
        let c = self.chat.lock().unwrap();
        let mut page: Vec<Value> = c
            .dms
            .iter()
            .filter(|m| {
                m["createdAt"].as_f64().is_some_and(|t| t < before)
                    && ((same(&m["fromNick"], nick) && same(&m["toNick"], peer))
                        || (same(&m["fromNick"], peer) && same(&m["toNick"], nick)))
            })
            .cloned()
            .collect();
        let skip = page.len().saturating_sub(limit);
        page.drain(..skip);
        json!({ "messages": page })
    }

    fn room_frames(&self, room: &str) -> Vec<Value> {
        self.chat
            .lock()
            .unwrap()
            .messages
            .iter()
            .filter(|m| m["roomSlug"] == room)
            .cloned()
            .collect()
    }

    async fn serve(&self, mut sock: TcpStream) {
        let mut buf = Vec::new();
        let head_end = loop {
            let mut chunk = [0u8; 4096];
            let Ok(n) = sock.read(&mut chunk).await else {
                return;
            };
            if n == 0 {
                return;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
        let mut lines = head.lines();
        let mut first = lines.next().unwrap_or_default().split(' ');
        let method = first.next().unwrap_or_default().to_owned();
        let target = first.next().unwrap_or_default().to_owned();
        let len: usize = lines
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, v)| v.trim().parse().ok())
            .unwrap_or(0);
        while buf.len() < head_end + len {
            let mut chunk = [0u8; 4096];
            match sock.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        let body = String::from_utf8_lossy(&buf[head_end..]).into_owned();
        self.chat
            .lock()
            .unwrap()
            .log
            .push((method.clone(), target.clone(), body.clone()));
        let path = target.split('?').next().unwrap_or_default().to_owned();
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        match (method.as_str(), parts.as_slice()) {
            ("GET", ["rooms"]) => {
                let rooms = json!({"rooms": [
                    {"slug": "general", "name": "#general", "description": "Anything goes", "pinnedMessageId": null},
                    {"slug": "help", "name": "#help", "description": null, "pinnedMessageId": null},
                ]});
                reply(&mut sock, 200, &rooms.to_string()).await;
            }
            ("GET", ["rooms", room, "stream"]) => {
                let room = (*room).to_owned();
                let (tx, mut rx) = mpsc::unbounded_channel::<String>();
                let replay = json!({
                    "type": "replay", "roomSlug": room,
                    "messages": self.room_frames(&room), "pinnedMessageId": null,
                });
                self.chat.lock().unwrap().streams.push((room, tx));
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n";
                if sock.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                let first = format!("retry: 200\ndata: {replay}\n\n");
                if sock.write_all(first.as_bytes()).await.is_err() {
                    return;
                }
                // Until the stream is dropped here (the sender goes) or the
                // client leaves.
                while let Some(data) = rx.recv().await {
                    let frame = format!("data: {data}\n\n");
                    if sock.write_all(frame.as_bytes()).await.is_err() {
                        return;
                    }
                }
            }
            ("GET", ["rooms", room, "messages"]) => {
                let _ = room;
                reply(&mut sock, 200, r#"{"messages":[]}"#).await;
            }
            ("POST", ["rooms", room, "messages"]) => {
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let msg = {
                    let mut c = self.chat.lock().unwrap();
                    c.next += 1;
                    let msg = json!({
                        "id": format!("live-{}", c.next), "roomSlug": room,
                        "nick": v["nick"], "body": v["body"], "isAdmin": false,
                        "createdAt": 1_800_000_000_000u64, "deletedAt": null,
                    });
                    c.messages.push(msg.clone());
                    let frame = json!({"type": "message", "message": msg}).to_string();
                    c.streams
                        .retain(|(r, tx)| r != room || tx.send(frame.clone()).is_ok());
                    msg
                };
                reply(&mut sock, 201, &json!({ "message": msg }).to_string()).await;
            }
            ("POST", ["dms"]) => {
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let (from, to, text) = (
                    v["from"].as_str().unwrap_or_default(),
                    v["to"].as_str().unwrap_or_default(),
                    v["body"].as_str().unwrap_or_default(),
                );
                if to.eq_ignore_ascii_case("banned-bob") {
                    reply(&mut sock, 403, r#"{"error":"nick banned"}"#).await;
                    return;
                }
                let msg = self.post_dm(from, to, text);
                reply(
                    &mut sock,
                    200,
                    &json!({"ok": true, "message": msg}).to_string(),
                )
                .await;
            }
            ("GET", ["dms", "stream"]) => {
                let nick = query(&target, "for").unwrap_or_default();
                let (tx, mut rx) = mpsc::unbounded_channel::<String>();
                self.chat.lock().unwrap().dm_streams.push((nick, tx));
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\nretry: 200\n\n";
                if sock.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                while let Some(data) = rx.recv().await {
                    let frame = format!("data: {data}\n\n");
                    if sock.write_all(frame.as_bytes()).await.is_err() {
                        return;
                    }
                }
            }
            ("GET", ["dms", "conversations"]) => {
                let nick = query(&target, "for").unwrap_or_default();
                reply(&mut sock, 200, &self.conversations(&nick).to_string()).await;
            }
            ("GET", ["dms", "conversation"]) => {
                let nick = query(&target, "for").unwrap_or_default();
                let peer = query(&target, "with").unwrap_or_default();
                let before = query(&target, "before")
                    .and_then(|b| b.parse().ok())
                    .unwrap_or(f64::INFINITY);
                let limit = query(&target, "limit")
                    .and_then(|l| l.parse().ok())
                    .unwrap_or(50);
                let page = self.conversation(&nick, &peer, before, limit);
                reply(&mut sock, 200, &page.to_string()).await;
            }
            _ => reply(&mut sock, 404, r#"{"error":"not found"}"#).await,
        }
    }
}

async fn reply(sock: &mut TcpStream, status: u16, body: &str) {
    let text = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(text.as_bytes()).await;
    let _ = sock.shutdown().await;
}

// ---- the window ------------------------------------------------------------------

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers over the shell's Community page (the engine
/// and the fake server work on their own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&CommunityPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).community_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `~/.claude/settings.json` (the user scope, under the pinned HOME).
fn user_settings(root: &std::path::Path) -> Value {
    std::fs::read_to_string(root.join("home").join(".claude").join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

#[test]
fn the_community_page_runs_over_the_engine_and_a_local_chat_server() {
    let w = world(test_bins::fake_claude(), &["Community"]);
    let rt = w.backend.handle();
    let fake = rt.block_on(FakeChat::start());
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store_path = w.root.path().join("local-storage.json");
    let store = LocalStore::open(&store_path);
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(1000.)));
    // As main.rs does, with the local chat server for the canonical one
    // (and a trailing slash, which `getCommunityServerUrl` drops).
    let community = TransportCommunityData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        rt.clone(),
        &format!("{}/", fake.url),
    );
    let client = community.client().to_owned();
    assert!(client.starts_with("claudius/electron-"), "{client}");
    let enc_client = claudius_community::page::encode(&client);
    assert_eq!(community.server_url(), fake.url);
    let community: Arc<dyn CommunityData> = Arc::new(community);
    shell.update(cx, |s, cx| s.set_community_data(community, cx));
    shell.update(cx, |s, cx| s.navigate(Route::Community, cx));

    // ── first visit: the prompt, and nothing sent to the chat server
    wait(cx, &shell, "the consent prompt", |cx, p| {
        (p?.hydrated && cx.debug_bounds("community-consent-prompt").is_some()).then_some(())
    });
    assert!(fake.log().is_empty());

    // ── Connect: the opt-in in the user settings, the rooms, the replay
    click(cx, "community-consent-accept");
    wait(cx, &shell, "the replay", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.connected
            && c.messages.len() == 2
            && c.rooms.len() == 2
            && !c.has_more
            && !c.loading_older
            && cx.debug_bounds("community-message-seed-0").is_some())
        .then_some(())
    });
    // (the PUT is fire-and-forget)
    wait(cx, &shell, "the opt-in on disk", |_, _| {
        (user_settings(w.root.path())["communityConsent"] == "yes").then_some(())
    });
    assert_eq!(
        fake.requests("GET", "/rooms?"),
        [(format!("/rooms?client={enc_client}"), String::new())]
    );
    assert_eq!(
        fake.requests("GET", "/rooms/general/stream")[0].0,
        format!("/rooms/general/stream?client={enc_client}")
    );
    // The auto backfill (on connect, before the replay) asked once and
    // found the start.
    let older = fake.requests("GET", "/rooms/general/messages");
    assert_eq!(older.len(), 1, "{older:?}");
    assert!(older[0].0.contains("limit=50"), "{}", older[0].0);
    assert!(older[0].0.ends_with(&format!("&client={enc_client}")));
    // Not an admin (no token): no members list.
    assert!(cx.debug_bounds("community-members-list").is_none());

    // ── the nickname: settings and store, the stream reopened under it
    assert!(cx.debug_bounds("community-nick-modal").is_some());
    let screen = cx.read(|cx| shell.read(cx).community_screen()).unwrap();
    cx.update(|window, cx| screen.update(cx, |s, cx| s.type_nick("ada lovelace", window, cx)));
    settle(cx);
    click(cx, "community-nick-join");
    wait(cx, &shell, "the nick's stream", |_, p| {
        let c = p?.chat.as_ref()?;
        (p?.nick() == Some("ada-lovelace") && c.connected).then_some(())
    });
    // (the PUT is fire-and-forget)
    wait(cx, &shell, "the nick on disk", |_, _| {
        (user_settings(w.root.path())["communityNick"] == "ada-lovelace").then_some(())
    });
    assert!(
        fake.requests("GET", "/rooms/general/stream")
            .iter()
            .any(|(p, _)| p
                == &format!("/rooms/general/stream?nick=ada-lovelace&client={enc_client}"))
    );

    // ── a post: sent with the nick, back through the stream, the box empty
    cx.update(|window, cx| {
        screen.update(cx, |s, cx| {
            s.type_message("  hello from native ", window, cx)
        })
    });
    settle(cx);
    click(cx, "community-send");
    wait(cx, &shell, "the posted message", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.messages.iter().any(|m| m.body == "hello from native")
            && c.composer.value.is_empty()
            && !c.composer.busy
            && cx.debug_bounds("community-message-live-1").is_some())
        .then_some(())
    });
    let posts = fake.requests("POST", "/rooms/general/messages");
    assert_eq!(
        posts,
        [(
            format!("/rooms/general/messages?client={enc_client}"),
            r#"{"nick":"ada-lovelace","body":"hello from native"}"#.to_owned()
        )]
    );

    // ── the server drops the stream: disconnected, then the 200 ms
    // reconnect (the stream's `retry:`) replays and connects again
    // (a message lands meanwhile: only the new replay carries it)
    let streams_before = fake.requests("GET", "/rooms/general/stream").len();
    fake.drop_streams();
    fake.store("general", "grace", "missed while away");
    let ids = wait(cx, &shell, "the reconnect", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.connected
            && fake.requests("GET", "/rooms/general/stream").len() > streams_before
            && c.messages.iter().any(|m| m.body == "missed while away")
            && cx.debug_bounds("community-message-live-2").is_some())
        .then(|| c.messages.iter().map(|m| m.id.clone()).collect::<Vec<_>>())
    });
    assert_eq!(
        ids,
        ["seed-0", "seed-1", "live-1", "live-2"],
        "merged, nothing doubled"
    );
    let reopened = fake.requests("GET", "/rooms/general/stream");
    assert_eq!(
        reopened.last().unwrap().0,
        format!("/rooms/general/stream?nick=ada-lovelace&client={enc_client}")
    );

    // ── another room
    click(cx, "community-room-help");
    wait(cx, &shell, "#help", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.current_room == "help"
            && c.connected
            && cx.debug_bounds("community-no-messages").is_some())
        .then_some(())
    });

    // ── direct messages (U16b): the list, the per-nick stream
    wait(cx, &shell, "the DM list", |cx, p| {
        let d = p?.dms()?;
        (d.connected
            && d.conversations.len() == 1
            && cx.debug_bounds("community-dm-conv-grace").is_some())
        .then_some(())
    });
    assert!(
        fake.requests("GET", "/dms/conversations")
            .iter()
            .all(|(p, _)| p == &format!("/dms/conversations?for=ada-lovelace&client={enc_client}"))
    );
    assert_eq!(
        fake.requests("GET", "/dms/stream")[0].0,
        format!("/dms/stream?for=ada-lovelace&client={enc_client}")
    );
    // A row opens its thread: the first page.
    click(cx, "community-dm-conv-grace");
    wait(cx, &shell, "grace's thread", |cx, p| {
        let d = p?.dms()?;
        (d.current_peer.as_deref() == Some("grace")
            && !d.has_more
            && cx.debug_bounds("community-dm-dm-seed").is_some())
        .then_some(())
    });
    let page = fake.requests("GET", "/dms/conversation?");
    assert_eq!(page.len(), 1, "{page:?}");
    assert!(
        page[0]
            .0
            .starts_with("/dms/conversation?for=ada-lovelace&with=grace&before="),
        "{}",
        page[0].0
    );
    assert!(
        page[0]
            .0
            .ends_with(&format!("&limit=50&client={enc_client}"))
    );
    assert!(cx.debug_bounds("community-room-name").is_none());
    // A reply: posted, back through the DM stream, the box empty.
    cx.update(|window, cx| screen.update(cx, |s, cx| s.type_dm(" thanks grace! ", window, cx)));
    settle(cx);
    click(cx, "community-dm-send");
    wait(cx, &shell, "the DM echo", |cx, p| {
        let d = p?.dms()?;
        let t = d.thread.as_ref()?;
        (d.messages.iter().any(|m| m.body == "thanks grace!")
            && t.draft.is_empty()
            && !t.sending
            && cx.debug_bounds("community-dm-dm-live-3").is_some())
        .then_some(())
    });
    assert_eq!(
        fake.requests("POST", "/dms"),
        [(
            format!("/dms?client={enc_client}"),
            r#"{"from":"ada-lovelace","to":"grace","body":"thanks grace!"}"#.to_owned()
        )]
    );
    // grace answers: it lands in the thread, the list follows.
    fake.post_dm("grace", "ada-lovelace", "anytime");
    wait(cx, &shell, "the incoming DM", |cx, p| {
        let d = p?.dms()?;
        (d.messages.iter().any(|m| m.body == "anytime")
            && d.conversations
                .first()
                .is_some_and(|c| c.last_message.body == "anytime")
            && cx.debug_bounds("community-dm-dm-live-4").is_some())
        .then_some(())
    });
    // The New DM modal: the server's refusal, then a first message.
    click(cx, "community-dm-new");
    assert!(cx.debug_bounds("community-new-dm-modal").is_some());
    cx.update(|window, cx| {
        screen.update(cx, |s, cx| {
            s.type_new_dm("banned-bob", "hello?", window, cx)
        })
    });
    settle(cx);
    click(cx, "community-new-dm-send");
    wait(cx, &shell, "the refusal", |cx, p| {
        let m = p?.dms()?.new_dm.clone()?;
        (m.err.as_deref() == Some("nick banned")
            && !m.busy
            && cx.debug_bounds("community-new-dm-error").is_some())
        .then_some(())
    });
    cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.type_new_dm("linus", "hey linus", window, cx))
    });
    settle(cx);
    click(cx, "community-new-dm-send");
    wait(cx, &shell, "linus's thread", |cx, p| {
        let d = p?.dms()?;
        (d.new_dm.is_none()
            && d.current_peer.as_deref() == Some("linus")
            // (the echo races the POST's answer: when the answer wins, the
            // peer change reopens the stream and the echo, and its list
            // refresh, are lost, as in the TS; the first page has it)
            && d.messages.iter().any(|m| m.body == "hey linus")
            && cx.debug_bounds("community-new-dm-modal").is_none())
        .then_some(())
    });
    // Every DM stream was for the nick, with the client id.
    assert!(
        fake.requests("GET", "/dms/stream")
            .iter()
            .all(|(p, _)| p == &format!("/dms/stream?for=ada-lovelace&client={enc_client}"))
    );

    // ── Disconnect: the opt-out in the settings, the opted-out screen
    click(cx, "community-opt-out");
    wait(cx, &shell, "the opted-out screen", |cx, p| {
        (p?.chat.is_none() && cx.debug_bounds("community-opted-out").is_some()).then_some(())
    });
    // (the PUT is fire-and-forget)
    wait(cx, &shell, "the opt-out on disk", |_, _| {
        (user_settings(w.root.path())["communityConsent"] == "no").then_some(())
    });
    let requests = fake.log().len();
    std::thread::sleep(Duration::from_millis(400));
    settle(cx);
    assert_eq!(
        fake.log().len(),
        requests,
        "nothing more goes to the chat server"
    );
    // The store holds the choices under the TS's keys, and (once the
    // 500 ms debounce runs out) the rooms' messages.
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(&store_path).unwrap()).unwrap();
    assert_eq!(stored["claudius.community.consent"], "no");
    assert_eq!(stored["claudius.community.nick"], "ada-lovelace");
    assert_eq!(stored["claudius.community.currentRoom"], "help");
    assert_eq!(stored["claudius.community.currentPeer"], "linus");
    let cache: Value =
        serde_json::from_str(stored["claudius.community.messages"].as_str().unwrap()).unwrap();
    let cached: Vec<&str> = cache["general"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(cached, ["seed-0", "seed-1", "live-1", "live-2"]);
    assert_eq!(cache["general"]["hasMore"], false);
    assert_eq!(cache["help"]["messages"], json!([]));

    w.shutdown();
}
