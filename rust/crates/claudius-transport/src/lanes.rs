//! [`Lanes`]: a session's writes reach the server in the order they were
//! made (GF183).
//!
//! The driver runs each request on its own task, so on a multi-thread
//! runtime two messages sent one right after the other could arrive
//! swapped (146 of 200 runs). A browser hands its requests to one network
//! stack in call order. Here a write takes its place in its session's lane
//! when it is made ([`Lanes::turn`]), and goes out once the one before it
//! was answered.
//!
//! Only the writes [`lane_of`] names take a place. The rest must not wait
//! behind a message: an interrupt, the answer to a permission or a
//! question, and every read.
//!
//! A write gives up its place after a while without an answer (the hold),
//! so a request that hangs can't keep the session's later messages back
//! for good.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_client::effect::{FetchOutcome, FetchRequest};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::Transport;

/// How long a message, or the start of the session it goes to, keeps the
/// ones after it waiting.
const MESSAGE_HOLD: Duration = Duration::from_secs(60);

/// The same for a setting (some wait on the CLI) and a draft.
const SETTING_HOLD: Duration = Duration::from_secs(10);

/// A lane's last place: its number, and what resolves once it is given up.
type Tail = (u64, oneshot::Receiver<()>);

#[derive(Default)]
struct Inner {
    next: u64,
    tails: HashMap<String, Tail>,
}

/// The lanes of a window's sessions. Clones share them, and they outlive
/// the driver: a page's last writes still go out in order, before the next
/// page's.
#[derive(Clone, Default)]
pub struct Lanes(Arc<Mutex<Inner>>);

impl std::fmt::Debug for Lanes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lanes")
    }
}

/// A place in a lane, given up when it is dropped.
pub struct Turn {
    lanes: Lanes,
    key: String,
    n: u64,
    after: Option<oneshot::Receiver<()>>,
    done: Option<oneshot::Sender<()>>,
}

impl Lanes {
    pub fn new() -> Self {
        Self::default()
    }

    /// The next place in the lane `key`.
    pub fn turn(&self, key: &str) -> Turn {
        let (done, wait) = oneshot::channel();
        let mut inner = self.0.lock().unwrap();
        inner.next += 1;
        let n = inner.next;
        let before = inner.tails.insert(key.to_owned(), (n, wait));
        Turn {
            lanes: self.clone(),
            key: key.to_owned(),
            n,
            after: before.map(|(_, rx)| rx),
            done: Some(done),
        }
    }

    /// Runs `req` over `transport`, in its lane if it has one. The place is
    /// taken here, not when the future first runs.
    pub fn fetch(
        &self,
        transport: Arc<dyn Transport>,
        req: FetchRequest,
    ) -> impl Future<Output = FetchOutcome> + Send + 'static {
        let turn = lane_of(req.method, &req.url, req.body.as_deref())
            .map(|(key, hold)| (self.turn(&key), hold));
        async move {
            match turn {
                Some((turn, hold)) => turn.run(hold, transport.fetch_outcome(&req)).await,
                None => transport.fetch_outcome(&req).await,
            }
        }
    }
}

impl Turn {
    /// Runs `work` once the places before are given up, giving up this one
    /// when it ends or `hold` later. `work` always runs to its end.
    pub async fn run<F: Future>(mut self, hold: Duration, work: F) -> F::Output {
        if let Some(before) = self.after.take() {
            let _ = before.await;
        }
        let mut work = std::pin::pin!(work);
        tokio::select! {
            biased;
            out = &mut work => return out,
            _ = tokio::time::sleep(hold) => self.give_up(),
        }
        work.await
    }

    fn give_up(&mut self) {
        if self.done.take().is_none() {
            return;
        }
        let mut inner = self.lanes.0.lock().unwrap();
        if inner
            .tails
            .get(&self.key)
            .is_some_and(|(n, _)| *n == self.n)
        {
            inner.tails.remove(&self.key);
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.give_up();
    }
}

/// The lane of a session's saved prompt draft.
pub fn draft_lane(session: &str) -> String {
    format!("draft {session}")
}

/// The lane a request goes in and how long it holds it, or `None` for one
/// that goes out at once.
pub fn lane_of(method: &str, url: &str, body: Option<&str>) -> Option<(String, Duration)> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let rest = path.strip_prefix("/api/sessions")?;
    // The body's session, for the two routes that don't name it in the path.
    let named = |key: &str| {
        serde_json::from_str::<Value>(body?)
            .ok()?
            .get(key)?
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    match (method, rest) {
        // Starting a session: what is sent to it needs it live.
        ("POST", "") => return Some((named("resume")?, MESSAGE_HOLD)),
        ("POST", "/rename") => return Some((named("sessionId")?, SETTING_HOLD)),
        _ => {}
    }
    let (id, route) = rest.strip_prefix('/')?.split_once('/')?;
    if route == "prompt-draft" {
        return Some((draft_lane(id), SETTING_HOLD));
    }
    if method == "GET" {
        return None;
    }
    let hold = match route.split('/').next()? {
        "input" => MESSAGE_HOLD,
        // Its reply comes when the command ends: it only waits its turn.
        "bash" => Duration::ZERO,
        "queue" | "goal" | "mode" | "model" | "effort" | "ultracode" | "fast" | "advisor"
        | "agent" => SETTING_HOLD,
        _ => return None,
    };
    Some((id.to_owned(), hold))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_sessions_own_writes_wait_their_turn() {
        let lane = |m: &str, u: &str, b: Option<&str>| lane_of(m, u, b).map(|(k, _)| k);
        let s = |k: &str| Some(k.to_owned());
        assert_eq!(lane("POST", "/api/sessions/a/input", None), s("a"));
        assert_eq!(lane("POST", "/api/sessions/a/bash", None), s("a"));
        assert_eq!(lane("POST", "/api/sessions/a/goal", None), s("a"));
        assert_eq!(lane("POST", "/api/sessions/a/mode", None), s("a"));
        assert_eq!(lane("DELETE", "/api/sessions/a/queue/q1", None), s("a"));
        let resume = Some(r#"{"resume":"a"}"#);
        assert_eq!(lane("POST", "/api/sessions", resume), s("a"));
        let rename = Some(r#"{"sessionId":"a","title":"t"}"#);
        assert_eq!(lane("POST", "/api/sessions/rename", rename), s("a"));
        // The draft has its own lane, its reads included.
        for m in ["GET", "PUT", "DELETE"] {
            let draft = lane(m, "/api/sessions/a/prompt-draft", None);
            assert_eq!(draft, s("draft a"), "{m}");
        }
        for (m, u, b) in [
            ("POST", "/api/sessions/a/interrupt", None),
            ("POST", "/api/sessions/a/permission", None),
            ("POST", "/api/sessions/a/ask-answer", None),
            ("POST", "/api/sessions/a/plan", None),
            ("POST", "/api/sessions/a/elicitation", None),
            ("GET", "/api/sessions/a/mode", None),
            ("GET", "/api/sessions", None),
            ("POST", "/api/sessions", Some("{}")),
            ("GET", "/api/sessions/a/stream?tail=20", None),
            ("PUT", "/api/open-tabs", None),
        ] {
            assert_eq!(lane(m, u, b), None, "{m} {u}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_turn_waits_for_the_one_before_or_its_hold() {
        let lanes = Lanes::new();
        let log: Arc<Mutex<Vec<&str>>> = Arc::default();
        let say = |what: &'static str, ms: u64| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push(what);
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
        };
        let hold = Duration::from_secs(1);
        let (a, b, c) = (lanes.turn("s"), lanes.turn("s"), lanes.turn("s"));
        let other = lanes.turn("t");
        // Whatever order they are polled in: the places were taken above.
        tokio::join!(
            c.run(hold, say("c", 0)),
            b.run(hold, say("b", 60_000)),
            a.run(hold, say("a", 10)),
            other.run(hold, say("other lane", 0)),
        );
        let mut log = log.lock().unwrap().clone();
        let at = log.iter().position(|w| *w == "other lane").unwrap();
        assert!(at < 2, "{log:?}: it doesn't wait for this lane");
        log.remove(at);
        assert_eq!(log, ["a", "b", "c"]);
        assert!(lanes.0.lock().unwrap().tails.is_empty(), "nothing kept");
    }

    #[tokio::test]
    async fn a_dropped_turn_lets_the_next_go() {
        let lanes = Lanes::new();
        let (a, b) = (lanes.turn("s"), lanes.turn("s"));
        drop(a);
        assert_eq!(b.run(MESSAGE_HOLD, async { 1 }).await, 1);
    }
}
