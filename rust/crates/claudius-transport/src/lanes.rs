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
//!
//! On quit ([`Lanes::begin_quit`]) a message still waiting its turn doesn't
//! go out any more: its caller keeps the text. [`Lanes::wait_saved`] waits
//! for the drafts (GF724).

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use claudius_client::effect::{FetchOutcome, FetchRequest};
use serde_json::Value;
use tokio::sync::{oneshot, watch};

use crate::Transport;
use crate::drafts::{Drafts, draft_of};

/// How long a message, or the start of the session it goes to, keeps the
/// ones after it waiting.
const MESSAGE_HOLD: Duration = Duration::from_secs(60);

/// The same for a setting (some wait on the CLI) and a draft.
pub(crate) const SETTING_HOLD: Duration = Duration::from_secs(10);

/// A lane's last place: its number, what resolves once it is given up, and
/// whether a session's start has it.
type Tail = (u64, oneshot::Receiver<()>, bool);

#[derive(Default)]
struct Inner {
    next: u64,
    tails: HashMap<String, Tail>,
}

/// The lanes of a window's sessions. Clones share them, and they outlive
/// the driver: a page's last writes still go out in order, before the next
/// page's.
#[derive(Clone, Default)]
pub struct Lanes(
    Arc<Mutex<Inner>>,
    Arc<Quit>,
    /// The drafts not saved yet (`drafts.rs`).
    pub(crate) Arc<Mutex<Drafts>>,
);

/// What a quit asks of the lanes, and what it waits for.
#[derive(Default)]
struct Quit {
    begun: watch::Sender<bool>,
    saving: Mutex<usize>,
    saved: Condvar,
}

/// A draft on its way to the server: [`Lanes::wait_saved`] waits until it is
/// dropped.
pub struct Saving(Arc<Quit>);

impl Drop for Saving {
    fn drop(&mut self) {
        *self.0.saving.lock().unwrap() -= 1;
        self.0.saved.notify_all();
    }
}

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
        self.place(key, false)
    }

    /// [`Self::turn`]; a session's `start` doesn't wait behind another start
    /// of it: it is the same request, tried again while the first gets no
    /// answer (GF1106).
    fn place(&self, key: &str, start: bool) -> Turn {
        let (done, wait) = oneshot::channel();
        let mut inner = self.0.lock().unwrap();
        inner.next += 1;
        let n = inner.next;
        let before = inner.tails.insert(key.to_owned(), (n, wait, start));
        Turn {
            lanes: self.clone(),
            key: key.to_owned(),
            n,
            after: before
                .filter(|(_, _, started)| !(start && *started))
                .map(|(_, rx, _)| rx),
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
            .map(|(key, hold)| (self.place(&key, req.url == "/api/sessions"), hold));
        let route = req.url.rsplit('/').next().unwrap_or_default();
        let message = req.method == "POST" && matches!(route, "input" | "bash");
        let saving = (req.method != "GET" && route == "prompt-draft").then(|| self.saving());
        // Here, as it may still wait its turn.
        let writing = transport.writing(req.method, &req.url);
        let quitting = self.quitting();
        let draft = draft_of(&req.url)
            .is_some()
            .then(|| self.fetch_draft(transport.clone(), req.clone()));
        async move {
            let _counted = (saving, writing);
            if let Some(draft) = draft {
                return match turn {
                    Some((turn, hold)) => turn.run(hold, draft).await,
                    None => draft.await,
                };
            }
            match turn {
                Some((mut turn, hold)) => {
                    if message {
                        let before = turn.after.take();
                        let mine = async {
                            if let Some(before) = before {
                                let _ = before.await;
                            }
                        };
                        tokio::select! {
                            biased;
                            () = quitting => return FetchOutcome::Failed("quitting".into()),
                            () = mine => {}
                        }
                    }
                    turn.run(hold, transport.fetch_outcome(&req)).await
                }
                None => transport.fetch_outcome(&req).await,
            }
        }
    }

    /// The app quits: a message that hasn't left yet stays here, and a draft
    /// that couldn't be saved is tried once more.
    pub fn begin_quit(&self) {
        self.1.begun.send_replace(true);
        self.drafts_quit();
    }

    /// Resolves once the quit has begun.
    pub fn quitting(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut begun = self.1.begun.subscribe();
        async move {
            if begun.wait_for(|b| *b).await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    /// Counts a draft as on its way until the guard is dropped.
    pub fn saving(&self) -> Saving {
        *self.1.saving.lock().unwrap() += 1;
        Saving(self.1.clone())
    }

    /// Blocks until no draft is on its way, at most `limit`. `false`: one
    /// still is.
    pub fn wait_saved(&self, limit: Duration) -> bool {
        let end = Instant::now() + limit;
        let mut n = self.1.saving.lock().unwrap();
        while *n > 0 {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            n = self.1.saved.wait_timeout(n, left).unwrap().0;
        }
        true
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
            .is_some_and(|(n, ..)| *n == self.n)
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
    use claudius_client::effect::FetchId;

    use super::*;
    use crate::{Request, StreamResponse, TransportError};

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

    /// GF1106: a start tried again goes out at once, and what is sent after
    /// it waits for it alone.
    #[tokio::test(start_paused = true)]
    async fn a_start_tried_again_does_not_wait_for_the_first() {
        let lanes = Lanes::new();
        let (first, again) = (lanes.place("s", true), lanes.place("s", true));
        let message = lanes.turn("s");
        let t0 = tokio::time::Instant::now();
        let stuck = tokio::spawn(first.run(MESSAGE_HOLD, std::future::pending::<()>()));
        again
            .run(MESSAGE_HOLD, tokio::time::sleep(Duration::from_secs(1)))
            .await;
        message.run(MESSAGE_HOLD, async {}).await;
        assert_eq!(t0.elapsed(), Duration::from_secs(1));
        stuck.abort();
    }

    #[tokio::test]
    async fn a_dropped_turn_lets_the_next_go() {
        let lanes = Lanes::new();
        let (a, b) = (lanes.turn("s"), lanes.turn("s"));
        drop(a);
        assert_eq!(b.run(MESSAGE_HOLD, async { 1 }).await, 1);
    }

    #[derive(Clone, Default)]
    struct Slow(Arc<Mutex<Vec<String>>>);

    #[async_trait::async_trait]
    impl Transport for Slow {
        async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
            self.0.lock().unwrap().push(req.url.clone());
            tokio::time::sleep(Duration::from_secs(5)).await;
            Err(TransportError::Network("slow".into()))
        }

        fn shared(&self) -> Arc<dyn Transport> {
            Arc::new(self.clone())
        }
    }

    /// GF724: only messages stay behind, and only those that haven't left.
    #[tokio::test(start_paused = true)]
    async fn a_quit_keeps_back_the_messages_that_wait() {
        let lanes = Lanes::new();
        let net = Arc::new(Slow::default());
        let fetch = |method: &'static str, route: &str| {
            let req = FetchRequest {
                id: FetchId(1),
                method,
                url: format!("/api/sessions/a/{route}"),
                headers: Vec::new(),
                body: None,
            };
            tokio::spawn(lanes.fetch(net.clone(), req))
        };
        let first = fetch("POST", "input");
        let (text, bash) = (fetch("POST", "input"), fetch("POST", "bash"));
        let (mode, draft) = (fetch("POST", "mode"), fetch("PUT", "prompt-draft"));
        tokio::time::sleep(Duration::from_secs(1)).await;
        lanes.begin_quit();
        let refused = FetchOutcome::Failed("quitting".into());
        assert_eq!(text.await.unwrap(), refused);
        assert_eq!(bash.await.unwrap(), refused);
        assert!(!lanes.wait_saved(Duration::ZERO), "the draft is out");
        assert_ne!(first.await.unwrap(), refused);
        mode.await.unwrap();
        draft.await.unwrap();
        // The draft's last try (GF969).
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert!(lanes.wait_saved(Duration::ZERO));
        let went = net.0.lock().unwrap().clone();
        let ends = |s: &str| went.iter().filter(|u| u.ends_with(s)).count();
        assert_eq!((ends("/input"), ends("/bash"), ends("/mode")), (1, 0, 1));
    }
}
