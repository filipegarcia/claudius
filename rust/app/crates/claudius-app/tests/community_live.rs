//! The Community page (U16a) in the shell, over the engine in this process
//! (a temporary HOME and config dir, the fake CLI, the updater off) and a
//! fake chat server started here on 127.0.0.1 (rooms, history, the event
//! stream, posting; never the real one): the consent prompt, "Connect"
//! writing `communityConsent` into the user settings, the rooms and the
//! replay over the stream, the nickname written as `communityNick` and the
//! stream reopened under it, a post coming back through the stream, a
//! stream drop and its reconnect, and "Disconnect" writing the opt-out.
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
