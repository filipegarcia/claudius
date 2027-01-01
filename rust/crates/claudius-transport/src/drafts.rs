//! The prompt drafts a window still has to save (GF969).
//!
//! The web page forgets a draft once it asked for its save, and doesn't look
//! at the answer. So one that can't be saved is gone with the next tab
//! switch, and a sent message whose draft can't be removed is back in the
//! box after a restart. Here each write is remembered until the server took
//! it: a read of that draft answers from memory, the write is tried again
//! ([`Lanes::draft_changes`] tells when that starts and ends), and once more
//! when the app quits.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::{Value, json};

use crate::Transport;
use crate::lanes::{Lanes, SETTING_HOLD, Saving, draft_lane};

/// The first wait before a write is tried again; each next one is twice as
/// long, up to [`LONGEST_WAIT`].
const FIRST_WAIT: Duration = Duration::from_secs(2);
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// A saved draft's read, and the body of the one to put after it: the body
/// that has both.
pub type Merge = fn(&FetchOutcome, &str) -> String;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// On its way.
    Sent,
    /// The server couldn't save it; it is tried again.
    Failed,
    /// The server has a draft no one could read yet, and keeps it (GF895).
    Refused,
    /// The server won't ever take it (an unknown session).
    Rejected,
}

/// The last write of a session's draft the server hasn't taken yet.
#[derive(Debug)]
struct Wish {
    rev: u64,
    /// The `PUT`'s body; `None`: cleared.
    body: Option<String>,
    state: State,
}

impl Wish {
    fn shown(&self) -> bool {
        self.body.is_some() && self.state != State::Sent
    }
}

#[derive(Default)]
pub(crate) struct Drafts {
    next: u64,
    wishes: HashMap<String, Wish>,
    /// The sessions whose draft is tried again.
    retrying: HashSet<String>,
    /// A quit waits for their last try.
    last_tries: HashMap<String, Saving>,
    quitting: bool,
    merge: Option<Merge>,
    listeners: Vec<UnboundedSender<String>>,
}

impl Drafts {
    fn tell(&mut self, id: &str) {
        self.listeners
            .retain(|tx| tx.unbounded_send(id.to_owned()).is_ok());
    }
}

/// The session of a draft's URL.
pub(crate) fn draft_of(url: &str) -> Option<&str> {
    url.split(['?', '#'])
        .next()?
        .strip_prefix("/api/sessions/")?
        .strip_suffix("/prompt-draft")
}

fn answer(body: String) -> FetchOutcome {
    FetchOutcome::Response { status: 200, body }
}

fn request(id: &str, method: &'static str, body: Option<String>) -> FetchRequest {
    FetchRequest {
        id: FetchId(0),
        method,
        url: format!("/api/sessions/{id}/prompt-draft"),
        headers: match body {
            Some(_) => vec![("Content-Type", "application/json")],
            None => Vec::new(),
        },
        body,
    }
}

/// Whether a `PUT`'s body holds anything.
fn holds_text(body: &str) -> bool {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    v["text"].as_str().is_some_and(|t| !t.is_empty())
        || v["images"].as_array().is_some_and(|a| !a.is_empty())
}

impl Lanes {
    fn drafts(&self) -> MutexGuard<'_, Drafts> {
        self.2.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How a draft that couldn't be read before is joined with the one typed
    /// since.
    pub fn merge_drafts_with(&self, merge: Merge) {
        self.drafts().merge = Some(merge);
    }

    /// Whether `session`'s draft is only in memory, because its save failed.
    pub fn draft_unsaved(&self, session: &str) -> bool {
        self.drafts().wishes.get(session).is_some_and(Wish::shown)
    }

    /// The sessions whose [`Self::draft_unsaved`] changed, from now on.
    pub fn draft_changes(&self) -> UnboundedReceiver<String> {
        let (tx, rx) = unbounded();
        self.drafts().listeners.push(tx);
        rx
    }

    /// Each draft that waits for its next try gets it now, and
    /// [`Self::wait_saved`] waits for that.
    pub(crate) fn drafts_quit(&self) {
        let mut d = self.drafts();
        d.quitting = true;
        for id in d.retrying.clone() {
            d.last_tries.insert(id, self.saving());
        }
    }

    /// Runs a draft's request without a place in its lane: for a caller that
    /// has one. A write is noted here, not when the future first runs.
    pub fn fetch_draft(
        &self,
        transport: Arc<dyn Transport>,
        req: FetchRequest,
    ) -> impl Future<Output = FetchOutcome> + Send + 'static {
        let id = draft_of(&req.url).unwrap_or_default().to_owned();
        let rev = (req.method != "GET").then(|| {
            let body = req.body.clone().filter(|b| holds_text(b));
            self.note(&id, body)
        });
        let lanes = self.clone();
        async move {
            match rev {
                None => lanes.read_draft(&transport, &id, &req).await,
                // A later write was saved first.
                Some(_) if !lanes.drafts().wishes.contains_key(&id) => {
                    answer(json!({"ok": true}).to_string())
                }
                Some(rev) => {
                    let outcome = transport.fetch_outcome(&req).await;
                    lanes.settle(&transport, &id, rev, &outcome);
                    outcome
                }
            }
        }
    }

    fn note(&self, id: &str, body: Option<String>) -> u64 {
        let mut d = self.drafts();
        d.next += 1;
        let rev = d.next;
        let before = d.wishes.get(id);
        let was = before.is_some_and(Wish::shown);
        // A save that fails keeps its notice while the next one is tried.
        let state = before.map_or(State::Sent, |w| w.state);
        let wish = Wish { rev, body, state };
        let changed = wish.shown() != was;
        d.wishes.insert(id.to_owned(), wish);
        if changed {
            d.tell(id);
        }
        rev
    }

    /// The draft as the window has it, if the server hasn't.
    async fn read_draft(
        &self,
        transport: &Arc<dyn Transport>,
        id: &str,
        req: &FetchRequest,
    ) -> FetchOutcome {
        let mine = {
            let d = self.drafts();
            d.wishes.get(id).map(|w| (w.state, w.body.clone()))
        };
        match mine {
            None => transport.fetch_outcome(req).await,
            Some((State::Refused, Some(_))) => {
                let read = transport.fetch_outcome(req).await;
                match self.join(id, &read) {
                    Some(body) => answer(body),
                    None => read,
                }
            }
            Some((_, Some(body))) => answer(body),
            Some((_, None)) => answer(json!({"text": "", "images": []}).to_string()),
        }
    }

    /// The draft kept back by a [`State::Refused`] one could be `read`: what
    /// was typed since goes after it. Returns the wish's body.
    fn join(&self, id: &str, read: &FetchOutcome) -> Option<String> {
        let mut d = self.drafts();
        let merge = d.merge;
        d.next += 1;
        let rev = d.next;
        let wish = d.wishes.get_mut(id)?;
        let mine = wish.body.clone()?;
        if wish.state != State::Refused || !read.ok() {
            return Some(mine);
        }
        let body = merge.map_or_else(|| mine.clone(), |m| m(read, &mine));
        *wish = Wish {
            rev,
            body: Some(body.clone()),
            state: State::Failed,
        };
        Some(body)
    }

    fn settle(&self, transport: &Arc<dyn Transport>, id: &str, rev: u64, outcome: &FetchOutcome) {
        let mut d = self.drafts();
        let Some(wish) = d.wishes.get_mut(id).filter(|w| w.rev == rev) else {
            return;
        };
        let was = wish.shown();
        let status = match outcome {
            FetchOutcome::Response { status, .. } => *status,
            FetchOutcome::Failed(_) => 0,
        };
        // A session the server doesn't know has no draft to remove.
        let done = outcome.ok() || (wish.body.is_none() && (400..500).contains(&status));
        wish.state = match status {
            409 => State::Refused,
            400..500 => State::Rejected,
            _ => State::Failed,
        };
        let (shown, again) = (!done && wish.shown(), wish.state != State::Rejected);
        if done {
            d.wishes.remove(id);
        }
        if shown != was {
            d.tell(id);
        }
        if done || !again || !d.retrying.insert(id.to_owned()) {
            return;
        }
        if d.quitting {
            d.last_tries.insert(id.to_owned(), self.saving());
        }
        drop(d);
        let (lanes, transport, id) = (self.clone(), transport.clone(), id.to_owned());
        tokio::spawn(async move { lanes.keep_trying(transport, id).await });
    }

    /// Tries `id`'s write again until the server took it, a last time when
    /// the app quits.
    async fn keep_trying(self, transport: Arc<dyn Transport>, id: String) {
        let mut wait = FIRST_WAIT;
        loop {
            let last = tokio::select! {
                biased;
                () = self.quitting() => true,
                () = tokio::time::sleep(wait) => false,
            };
            wait = (wait * 2).min(LONGEST_WAIT);
            let turn = self.turn(&draft_lane(&id));
            turn.run(SETTING_HOLD, self.try_again(&transport, &id, last))
                .await;
            let mut d = self.drafts();
            let waits = d.wishes.get(&id).is_some_and(|w| {
                // One on its way for the first time reports for itself.
                matches!(w.state, State::Failed | State::Refused)
            });
            if last || !waits {
                d.retrying.remove(&id);
                let guard = d.last_tries.remove(&id);
                drop(d);
                drop(guard);
                return;
            }
        }
    }

    async fn try_again(&self, transport: &Arc<dyn Transport>, id: &str, last: bool) {
        let refused = |d: &Drafts| {
            let w = d.wishes.get(id);
            w.is_some_and(|w| w.state == State::Refused && w.body.is_some())
        };
        // The box doesn't show the draft the server keeps, so what is typed
        // there next would replace it: joined only when the box goes.
        if last && refused(&self.drafts()) {
            let read = transport.fetch_outcome(&request(id, "GET", None)).await;
            self.join(id, &read);
        }
        let (rev, req) = {
            let d = self.drafts();
            let Some(w) = d.wishes.get(id) else {
                return;
            };
            let req = match &w.body {
                Some(body) => request(id, "PUT", Some(body.clone())),
                None => request(id, "DELETE", None),
            };
            (w.rev, req)
        };
        let outcome = transport.fetch_outcome(&req).await;
        self.settle(transport, id, rev, &outcome);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use bytes::Bytes;
    use http::HeaderMap;

    use super::*;
    use crate::{Request, StreamResponse, TransportError};

    /// A server with one draft: `status` is what its writes answer (a read
    /// fails with a 500 then).
    #[derive(Clone)]
    struct Server(Arc<Mutex<State>>);

    /// The status, the draft's body and the methods asked.
    type State = (u16, Option<String>, Vec<String>);

    impl Server {
        fn new(status: u16, draft: Option<&str>) -> Arc<Server> {
            let draft = draft.map(|t| json!({ "text": t }).to_string());
            Arc::new(Server(Arc::new(Mutex::new((status, draft, Vec::new())))))
        }

        fn works(&self) {
            self.0.lock().unwrap().0 = 200;
        }

        fn text(&self) -> Option<String> {
            let s = self.0.lock().unwrap();
            let v: Value = serde_json::from_str(s.1.as_deref()?).unwrap();
            v["text"].as_str().map(str::to_owned)
        }

        fn calls(&self) -> usize {
            self.0.lock().unwrap().2.len()
        }
    }

    #[async_trait::async_trait]
    impl Transport for Server {
        async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
            let mut s = self.0.lock().unwrap();
            s.2.push(req.method.clone());
            let status = match (s.0, req.method.as_str()) {
                // As the server keeps a draft no one read (GF895).
                (409, "GET") => 200,
                (status, _) => status,
            };
            let mut body = json!({"ok": status == 200}).to_string();
            if status == 200 {
                match req.method.as_str() {
                    "GET" => {
                        body =
                            s.1.clone()
                                .unwrap_or_else(|| json!({"text": ""}).to_string());
                        s.0 = 200;
                    }
                    "PUT" => s.1 = Some(String::from_utf8(req.body.unwrap().to_vec()).unwrap()),
                    _ => s.1 = None,
                }
            }
            let body = futures::stream::iter([Ok(Bytes::from(body))]);
            Ok(StreamResponse {
                status,
                headers: HeaderMap::new(),
                body: Box::pin(body),
            })
        }

        fn shared(&self) -> Arc<dyn Transport> {
            Arc::new(self.clone())
        }
    }

    async fn put(lanes: &Lanes, net: &Arc<Server>, text: &str) {
        let body = json!({ "text": text }).to_string();
        let req = request("a", "PUT", Some(body));
        lanes.fetch(net.clone(), req).await;
    }

    async fn clear(lanes: &Lanes, net: &Arc<Server>) {
        lanes.fetch(net.clone(), request("a", "DELETE", None)).await;
    }

    async fn read(lanes: &Lanes, net: &Arc<Server>) -> String {
        let got = lanes.fetch(net.clone(), request("a", "GET", None)).await;
        got.read_json().unwrap()["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    async fn secs(n: u64) {
        tokio::time::sleep(Duration::from_secs(n)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_draft_that_is_not_saved_is_kept_and_tried_again() {
        let (lanes, net) = (Lanes::new(), Server::new(500, None));
        let mut told = lanes.draft_changes();
        put(&lanes, &net, "half a").await;
        assert!(lanes.draft_unsaved("a"));
        put(&lanes, &net, "half a thought").await;
        assert_eq!(read(&lanes, &net).await, "half a thought");
        secs(20).await;
        assert!(lanes.draft_unsaved("a") && net.calls() > 3);
        net.works();
        secs(31).await;
        assert_eq!(net.text().as_deref(), Some("half a thought"));
        assert!(!lanes.draft_unsaved("a"));
        // Told once that it failed, once that it is saved; and nothing goes
        // on afterwards.
        assert_eq!(told.try_recv().unwrap(), "a");
        assert_eq!(told.try_recv().unwrap(), "a");
        assert!(told.try_recv().is_err());
        let calls = net.calls();
        secs(120).await;
        assert_eq!(net.calls(), calls);
    }

    #[tokio::test(start_paused = true)]
    async fn a_sent_message_does_not_come_back() {
        let (lanes, net) = (Lanes::new(), Server::new(500, Some("sent")));
        clear(&lanes, &net).await;
        assert!(!lanes.draft_unsaved("a"), "no text is at risk");
        assert_eq!(read(&lanes, &net).await, "");
        net.works();
        secs(3).await;
        assert_eq!(net.text(), None);
        assert_eq!(read(&lanes, &net).await, "");
    }

    #[tokio::test(start_paused = true)]
    async fn a_quit_tries_once_more() {
        let (lanes, net) = (Lanes::new(), Server::new(500, Some("sent")));
        clear(&lanes, &net).await;
        net.works();
        lanes.begin_quit();
        assert!(!lanes.wait_saved(Duration::ZERO), "the last try is due");
        secs(0).await;
        tokio::task::yield_now().await;
        assert!(lanes.wait_saved(Duration::ZERO));
        assert_eq!(net.text(), None);
    }

    /// GF895's draft, which the server keeps until someone read it, comes
    /// before what was typed meanwhile.
    #[tokio::test(start_paused = true)]
    async fn a_draft_no_one_could_read_is_not_replaced() {
        let (lanes, net) = (Lanes::new(), Server::new(409, Some("old")));
        lanes.merge_drafts_with(|read, mine| {
            let old = read.read_json().unwrap()["text"].clone();
            let mine: Value = serde_json::from_str(mine).unwrap();
            let (old, mine) = (old.as_str().unwrap(), mine["text"].as_str().unwrap());
            json!({ "text": format!("{old}\n{mine}") }).to_string()
        });
        put(&lanes, &net, "new").await;
        secs(10).await;
        assert_eq!(net.text().as_deref(), Some("old"));
        assert!(lanes.draft_unsaved("a"));
        assert_eq!(read(&lanes, &net).await, "old\nnew");
        secs(31).await;
        assert_eq!(net.text().as_deref(), Some("old\nnew"));
        assert!(!lanes.draft_unsaved("a"));
    }

    #[tokio::test(start_paused = true)]
    async fn an_unknown_session_is_not_asked_again() {
        let (lanes, net) = (Lanes::new(), Server::new(404, None));
        put(&lanes, &net, "text").await;
        secs(120).await;
        assert_eq!(net.calls(), 1);
        assert!(lanes.draft_unsaved("a"));
        assert_eq!(read(&lanes, &net).await, "text");
        clear(&lanes, &net).await;
        assert!(!lanes.draft_unsaved("a"));
    }
}
