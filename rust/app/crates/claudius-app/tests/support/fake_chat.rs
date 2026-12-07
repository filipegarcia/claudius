//! The fake chat server the Community live tests start on 127.0.0.1
//! (rooms, history, the event streams, posting, the DMs): never the real
//! one. Shared by `community_live.rs` (U16a/U16b) and
//! `community_notifications_live.rs` (U16c).

#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

#[derive(Default)]
pub struct Chat {
    /// `(method, path?query, body)` of every request.
    pub log: Vec<(String, String, String)>,
    pub messages: Vec<Value>,
    pub streams: Vec<(String, mpsc::UnboundedSender<String>)>,
    pub next: u64,
    /// The DMs, in insertion order.
    pub dms: Vec<Value>,
    /// The DM streams: nick and sender.
    pub dm_streams: Vec<(String, mpsc::UnboundedSender<String>)>,
}

/// A query parameter as sent (the nicks need no decoding).
pub fn query(target: &str, key: &str) -> Option<String> {
    let q = target.split_once('?')?.1;
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| v.to_owned())
    })
}

/// `LOWER(a) = LOWER(b)` over JSON strings.
pub fn same(a: &Value, b: &str) -> bool {
    a.as_str()
        .is_some_and(|a| a.to_lowercase() == b.to_lowercase())
}

#[derive(Clone)]
pub struct FakeChat {
    pub url: String,
    pub chat: Arc<Mutex<Chat>>,
}

impl FakeChat {
    pub async fn start() -> FakeChat {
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

    pub fn log(&self) -> Vec<(String, String, String)> {
        self.chat.lock().unwrap().log.clone()
    }

    pub fn requests(&self, method: &str, prefix: &str) -> Vec<(String, String)> {
        self.log()
            .into_iter()
            .filter(|(m, p, _)| m == method && p.starts_with(prefix))
            .map(|(_, p, b)| (p, b))
            .collect()
    }

    /// Ends every open stream (the server restarting).
    pub fn drop_streams(&self) {
        self.chat.lock().unwrap().streams.clear();
    }

    /// A message stored without a frame (posted while the stream was down).
    pub fn store(&self, room: &str, nick: &str, body: &str) {
        let mut c = self.chat.lock().unwrap();
        c.next += 1;
        let (id, at) = (format!("live-{}", c.next), 1_800_000_000_000u64 + c.next);
        c.messages.push(json!({
            "id": id, "roomSlug": room, "nick": nick, "body": body, "isAdmin": false,
            "createdAt": at, "deletedAt": null,
        }));
    }

    /// A message from `nick` in `room`, stored and sent to the room's
    /// streams as a `message` frame (another user posting, U16c).
    pub fn post(&self, room: &str, nick: &str, body: &str) -> Value {
        let mut c = self.chat.lock().unwrap();
        c.next += 1;
        let msg = json!({
            "id": format!("live-{}", c.next), "roomSlug": room, "nick": nick,
            "body": body, "isAdmin": false,
            "createdAt": 1_800_000_000_000u64 + c.next, "deletedAt": null,
        });
        c.messages.push(msg.clone());
        let frame = json!({"type": "message", "message": msg}).to_string();
        c.streams
            .retain(|(r, tx)| r != room || tx.send(frame.clone()).is_ok());
        msg
    }

    /// A DM from `from` to `to`, stored and sent to both nicks' streams.
    pub fn post_dm(&self, from: &str, to: &str, body: &str) -> Value {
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
    pub fn conversations(&self, nick: &str) -> Value {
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
    pub fn conversation(&self, nick: &str, peer: &str, before: f64, limit: usize) -> Value {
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

    pub fn room_frames(&self, room: &str) -> Vec<Value> {
        self.chat
            .lock()
            .unwrap()
            .messages
            .iter()
            .filter(|m| m["roomSlug"] == room)
            .cloned()
            .collect()
    }

    pub async fn serve(&self, mut sock: TcpStream) {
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

pub async fn reply(sock: &mut TcpStream, status: u16, body: &str) {
    let text = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(text.as_bytes()).await;
    let _ = sock.shutdown().await;
}
