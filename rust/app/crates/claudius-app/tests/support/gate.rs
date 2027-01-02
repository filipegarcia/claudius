//! A transport whose replies a test holds back (GF176): every request is
//! logged as it enters [`Transport::send`] (it "reached the server"), then
//! waits while a [`Gate`] matches it, then gets the answer of the newest
//! rule that takes it. `#[path]`-included.
#![allow(dead_code)] // each includer uses a different part

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use claudius_transport::{Request, StreamResponse, Transport, TransportError};
use futures::StreamExt as _;
use http::HeaderMap;
use serde_json::{Value, json};
use tokio::sync::watch;

/// How long a test waits for something before it fails.
pub const LIMIT: Duration = Duration::from_secs(30);

/// A request as it reached the server.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub method: String,
    pub url: String,
    pub body: Value,
}

type Rule = Arc<dyn Fn(&Seen) -> Option<(u16, Value)> + Send + Sync>;
type Match = Arc<dyn Fn(&Seen) -> bool + Send + Sync>;

#[derive(Default)]
struct Inner {
    log: Mutex<Vec<Seen>>,
    rules: Mutex<Vec<Rule>>,
    gates: Mutex<Vec<(Match, watch::Receiver<bool>)>>,
}

/// A rule's status for a request whose connection is cut.
#[allow(dead_code)]
pub const CUT: u16 = 0;

/// Holds the requests it matches until it is opened (or dropped).
pub struct Gate(watch::Sender<bool>);

impl Gate {
    pub fn open(self) {
        self.0.send_replace(true);
    }
}

/// The server. By default a create answers the session it resumes (or
/// `fresh-<n>`), a stream sends `replay_done` and `ready` and stays open,
/// the prompt drafts are stored, and anything else answers `{"ok":true}`.
#[derive(Clone, Default)]
pub struct Gated(Arc<Inner>);

impl Gated {
    pub fn new() -> Gated {
        let g = Gated::default();
        let made = Mutex::new(0);
        g.answer(move |r| {
            if r.url == "/api/sessions" && r.method == "POST" {
                let id = match r.body.get("resume").and_then(Value::as_str) {
                    Some(id) => id.to_owned(),
                    None => {
                        let mut n = made.lock().unwrap();
                        *n += 1;
                        format!("fresh-{n}")
                    }
                };
                return Some((200, json!({ "id": id })));
            }
            if r.url == "/api/sessions" {
                return Some((200, json!([])));
            }
            Some((200, json!({ "ok": true })))
        });
        let drafts: Mutex<std::collections::HashMap<String, Value>> = Mutex::default();
        g.answer(move |r| {
            let id = r.url.strip_suffix("/prompt-draft")?.to_owned();
            let mut d = drafts.lock().unwrap();
            match r.method.as_str() {
                "PUT" => {
                    d.insert(id, r.body.clone());
                }
                "DELETE" => {
                    d.remove(&id);
                }
                _ => return Some((200, d.get(&id).cloned().unwrap_or(json!({"text": ""})))),
            }
            Some((200, json!({ "ok": true })))
        });
        g
    }

    /// Adds a rule; the newest that answers wins. The status [`CUT`] is no
    /// reply at all.
    pub fn answer(&self, f: impl Fn(&Seen) -> Option<(u16, Value)> + Send + Sync + 'static) {
        self.0.rules.lock().unwrap().push(Arc::new(f));
    }

    /// Holds every request `f` matches from now on.
    pub fn hold(&self, f: impl Fn(&Seen) -> bool + Send + Sync + 'static) -> Gate {
        let (tx, rx) = watch::channel(false);
        self.0.gates.lock().unwrap().push((Arc::new(f), rx));
        Gate(tx)
    }

    /// Holds the resume of `session`.
    pub fn hold_wake(&self, session: &str) -> Gate {
        let id = session.to_owned();
        self.hold(move |r| {
            r.method == "POST"
                && r.url == "/api/sessions"
                && r.body.get("resume").and_then(Value::as_str) == Some(id.as_str())
        })
    }

    pub fn log(&self) -> Vec<Seen> {
        self.0.log.lock().unwrap().clone()
    }

    /// The requests of `method` whose URL ends with `suffix`, oldest first.
    pub fn seen(&self, method: &str, suffix: &str) -> Vec<Seen> {
        self.log()
            .into_iter()
            .filter(|r| r.method == method && r.url.ends_with(suffix))
            .collect()
    }

    /// The texts posted to `session`'s input, oldest first.
    pub fn inputs(&self, session: &str) -> Vec<String> {
        self.seen("POST", &format!("/api/sessions/{session}/input"))
            .iter()
            .map(|r| r.body["text"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    /// `session`'s stored draft, asked for as the composer does.
    pub fn draft(&self, session: &str) -> Value {
        let seen = Seen {
            method: "GET".into(),
            url: format!("/api/sessions/{session}/prompt-draft"),
            body: Value::Null,
        };
        self.reply(&seen).1
    }

    fn reply(&self, seen: &Seen) -> (u16, Value) {
        let rules = self.0.rules.lock().unwrap().clone();
        rules
            .iter()
            .rev()
            .find_map(|r| r(seen))
            .unwrap_or((404, json!({ "error": "no rule" })))
    }
}

#[async_trait]
impl Transport for Gated {
    async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
        let seen = Seen {
            method: req.method.to_ascii_uppercase(),
            url: req.url.clone(),
            body: req
                .body
                .as_ref()
                .and_then(|b| serde_json::from_slice(b).ok())
                .unwrap_or(Value::Null),
        };
        self.0.log.lock().unwrap().push(seen.clone());
        let gates: Vec<_> = self
            .0
            .gates
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m(&seen))
            .map(|(_, rx)| rx.clone())
            .collect();
        for mut rx in gates {
            let _ = rx.wait_for(|open| *open).await;
        }
        let mut headers = HeaderMap::new();
        let stream = seen
            .url
            .split('?')
            .next()
            .is_some_and(|p| p.ends_with("/stream"));
        if stream {
            headers.insert("content-type", "text/event-stream".parse().unwrap());
            let id = seen.url.split('/').nth(3).unwrap_or_default().to_owned();
            let mut events = vec![
                json!({"type": "replay_done", "hasMoreAbove": false}),
                json!({"type": "ready", "sessionId": id}),
            ];
            // A rule that answers a stream with an array adds its events.
            if let (_, Value::Array(more)) = self.reply(&seen) {
                events.extend(more);
            }
            let events: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
            let first = futures::stream::iter([Ok(Bytes::from(events))]);
            return Ok(StreamResponse {
                status: 200,
                headers,
                body: Box::pin(first.chain(futures::stream::pending())),
            });
        }
        headers.insert("content-type", "application/json".parse().unwrap());
        let (status, body) = self.reply(&seen);
        if status == CUT {
            return Err(TransportError::Network("cut".into()));
        }
        let body = Bytes::from(body.to_string());
        Ok(StreamResponse {
            status,
            headers,
            body: Box::pin(futures::stream::iter([Ok(body)])),
        })
    }

    fn shared(&self) -> Arc<dyn Transport> {
        Arc::new(self.clone())
    }
}

/// Waits until `f` holds.
pub fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Room for something that must not happen.
pub fn a_moment() {
    std::thread::sleep(Duration::from_millis(150));
}
