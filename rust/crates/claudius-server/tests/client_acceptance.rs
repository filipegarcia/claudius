//! U01l, step 1: record what the chat client sees from the real server.
//!
//! Each scenario runs a session on the real `claudius` binary with the fake
//! CLI (`claudius-fake-claude`, scripted by `FAKE_CLAUDE_SCRIPT`) in a temp
//! world (state home, CLI config dir, project; the updater off), driven the
//! way `useSession` drives it from a fresh page (`http://localhost:3000/`):
//! the boot (`/api/sessions/open-tabs`, the create, the bind's five GETs),
//! the stream (`/api/sessions/<id>/stream?tail=20&tabId=<the hook's tab>`)
//! and the hook's actions as the requests the hook sends (`send` is a POST
//! to `/input` with the hook's counted uuid, and so on). The log keeps every
//! SSE `data` line in arrival order, and every request with the reply the
//! server gave, at the point the hook makes it: the boot's in `boot`, an
//! action's and an event's own (`replay_done` → `/pending-prompts`) on its
//! step.
//!
//! `rust/scripts/client-session-golden.mjs acceptance` replays the log
//! through the real hook (checking that the hook sends exactly the logged
//! requests), and `claudius-client`'s `client_session_golden.rs` replays
//! the hook's recording through `ChatState` (U01l, steps 2 and 3).
//!
//! Without `CLIENT_ACCEPTANCE_RECORD=1` this test records afresh and
//! compares with the committed log, so a server change that alters what the
//! client sees fails here; `rust/scripts/client-acceptance-record.sh`
//! re-records both fixtures (it records twice: the two must agree).
//!
//! The normalization pass ([`Normalizer`]) makes the log deterministic:
//! - the world's paths become `/work/proj` (the project, also as the CLI's
//!   `-work-proj` project dir name), `/home/u/.claude` (the CLI config dir),
//!   `/home/u/.claudius` (the state home) and `/tmp/world` (the rest); the
//!   project's real path keeps the recording Mac's length ([`world`]), so a
//!   size that counts it (a transcript's `fileSize`) is the same anywhere;
//! - every UUID the server or the CLI made (all but the hook's own counted
//!   `00000000-0000-4000-8000-…`) becomes `00000000-0000-4000-a000-<n>`, and
//!   every simple (undashed) one `0000000000004000a000<n>`, numbered by first
//!   appearance;
//! - every Unix-ms number and ISO time string inside the recording's
//!   wall-clock window becomes the hook's fake clock at the step it arrives
//!   on (the recorder's `NOW` plus the steps' `dt`s), so the time the
//!   server stamped is the time the client sees it.
//!
//! Where the server races itself, the log takes one outcome, the same every
//! time (each is one the browser can see too). The test waits for an event
//! or holds the CLI on a gate rather than counting on a delay, so a slow
//! machine (CI's macOS runners) records the same log:
//! - the CLI's init, and the applied effort the server then asks it for,
//!   land before the hook's stream opens (a probe stream, with no tab id,
//!   waits for both), so they are in the replay and the snapshot;
//! - a scripted permission request (or MCP elicitation) waits on a gate
//!   the driver opens once the assistant message holding its tool call is
//!   on the stream ([`Driver::tool_call`]): the server sends the message
//!   and the request from different tasks;
//! - a turn waits on a gate file (`$GATE`) where the log needs the server
//!   mid-turn (a queued prompt, a dropped stream);
//! - the `refreshSessions` replies of a `result` that drains a queued prompt
//!   are taken once the drained turn runs (held on its gate);
//! - the queued-prompt scenario leaves the CLI's `get_usage` unanswered (the
//!   plan usage is fetched fire-and-forget after each turn, racing the
//!   drain), and the user settings turn the 5 % feedback nudge off;
//! - after a `/model`, the server asks the CLI for the applied effort
//!   (`get_settings`) and, once the turn ends, for the plan usage
//!   (`get_usage`), and which request reaches the CLI first is a race: the
//!   CLI answers the first once the hook has seen the turn's end (so
//!   `effort_applied` follows it) and leaves that turn's `get_usage`
//!   unanswered.
//!
//! U01s adds sessions the hook drives across more than one stream or past
//! its timers:
//! - `createNewSession` / `switchSession` move the hook to another live
//!   session: the outgoing stream closes, the create (with the CLI's init
//!   waited for, as at boot) or wake POST and the bind's GETs are the
//!   action's requests, and the new stream's `onopen` is a step of its own;
//! - a scenario with `before` reloads the page on a session a previous page
//!   left mid-turn (`?session=<id>`; that page's requests are off the log);
//! - the recovery rebind follows the hook's backoff (1 s, doubling with each
//!   rebind whose stream fails before it opens, back to 1 s after an
//!   `onopen`);
//! - the hook's clock (the steps' `dt`s) never passes its 30 s poll
//!   unnoticed: [`Driver::poll`] waits for it and logs the `refreshSessions`
//!   it makes when a turn is in flight, and any other step that would cross
//!   it fails the recording;
//! - an MCP elicitation is the CLI's `elicitation` control request (the
//!   init lists the server); its withdrawal is a `control_cancel_request`.
//!
//! Checking (not recording), the driver also waits, before each step that
//! isn't an event, for every event the committed log has before that step
//! ([`Driver::pace`]), so an event that comes late on a slow machine isn't
//! logged after the step. A failure prints where the fresh log first parts
//! from the committed one (the scenario, the step and both sides).
#![cfg(unix)]

mod common;

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use claudius_core::paths::sdk_project_dir_name;
use common::{Server, World};
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use serde_json::{Map, Value, json};

type HttpClient = Client<HttpConnector, Full<Bytes>>;

/// The hook's tab id under the recorder's counted `getRandomValues`.
const TAB_ID: &str = "tab-0b30557a9fc4e90e";
/// The recorder's fake clock at mount (`NOW` in client-session-golden.mjs).
const NOW: i64 = 1_763_300_000_000;
/// The fake clock's move before an SSE message and before an action.
const DT_EVENT: i64 = 100;
const DT_ACTION: i64 = 1000;
/// The project's real path length on the Mac that recorded the log
/// (`/private/var/folders/<2>/<28>/T/.tmpXXXXXX/project`).
const PROJECT_PATH_LEN: usize = 75;
/// How long the stream must stay quiet before the next action.
const SETTLE: Duration = Duration::from_millis(400);
/// When checking against the committed log, how long to wait for an event
/// the log has before the next action ([`Driver::settle`]).
const EXPECTED_WAIT: Duration = Duration::from_secs(20);

fn log_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../claudius-client/tests/fixtures/client_acceptance_sse.json")
}

/// An SSE reader over the stream's (decoded) body: the `data` of each event.
struct Sse {
    body: hyper::body::Incoming,
    buf: String,
}

impl Sse {
    /// The next `data`, or `None` if nothing comes within `wait`.
    async fn next(&mut self, wait: Duration) -> Option<String> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            if let Some(i) = self.buf.find("\n\n") {
                let frame: String = self.buf.drain(..i + 2).collect();
                // Newer than the log (`session_fake.rs` has it).
                if frame.contains(r#""type":"prompt_settled","kind":"plan""#) {
                    continue;
                }
                if let Some(data) = frame.strip_prefix("data: ") {
                    return Some(data.trim_end_matches('\n').to_owned());
                }
                continue; // `: ping`
            }
            let f = tokio::time::timeout_at(deadline, self.body.frame())
                .await
                .ok()?;
            let f = f.expect("the stream ended").unwrap();
            if let Ok(d) = f.into_data() {
                self.buf.push_str(std::str::from_utf8(&d).unwrap());
            }
        }
    }
}

/// One scenario's session, driven as the hook drives it.
struct Driver {
    c: HttpClient,
    base: String,
    id: String,
    sse: Option<Sse>,
    /// The hook's `crypto.randomUUID()` count (the recorder's is per
    /// scenario, from 1).
    uuids: u32,
    boot: Vec<Value>,
    steps: Vec<Value>,
    /// The `pendingPlan`'s request id, for `resolvePlan`.
    plan_request: Option<String>,
    /// Where `$GATE` points ([`Driver::open_gate`]).
    gates: std::path::PathBuf,
    /// The server's queue length, as the last `queue:updated` said.
    queued: usize,
    /// A `result` step whose `refreshSessions` replies wait for the drained
    /// turn (see [`Driver::event`]).
    deferred: Option<usize>,
    /// The hook's fake clock after the last logged step (the recorder's
    /// `NOW` plus every step's `dt`).
    clock: i64,
    /// When the hook's 30 s poll fires next (armed at mount): only
    /// [`Driver::poll`] may move the clock past it.
    next_poll: i64,
    /// Checking against the committed log: which of its steps are SSE
    /// events (`data`), so [`Driver::pace`] waits for every event it has
    /// before the next action, however slow the machine. `None` when
    /// recording, or once a wait for one ran out.
    expected: Option<Vec<bool>>,
}

fn rec_fetch(method: &str, path: &str, body: Option<&str>, status: u16, text: &str) -> Value {
    let mut f = Map::new();
    f.insert("method".into(), json!(method));
    f.insert("url".into(), json!(path));
    if let Some(b) = body {
        f.insert("body".into(), json!(b));
    }
    f.insert("status".into(), json!(status));
    f.insert("response".into(), json!(text));
    Value::Object(f)
}

impl Driver {
    async fn request(&self, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
        let mut req = hyper::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.base));
        if body.is_some() {
            req = req.header("content-type", "application/json");
        }
        let req = req
            .body(Full::new(Bytes::from(body.unwrap_or_default().to_owned())))
            .unwrap();
        let resp = tokio::time::timeout(Duration::from_secs(60), self.c.request(req))
            .await
            .unwrap_or_else(|_| panic!("{method} {path}: no reply in 60 s"))
            .unwrap();
        let status = resp.status().as_u16();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    /// Log a step, moving the hook's clock by its `dt`. A step that would
    /// take the clock past the 30 s poll fails: the poll's requests are the
    /// hook's too, so a scenario that runs that long logs them with
    /// [`Driver::poll`].
    fn push_step(&mut self, step: Value) {
        self.clock += step["dt"].as_i64().unwrap();
        assert!(
            self.clock < self.next_poll,
            "the hook's 30 s poll fires in this step: log it with `poll`"
        );
        self.steps.push(step);
    }

    /// A request the hook makes, with the server's reply, as logged.
    async fn fetch(&self, method: &str, path: &str, body: Option<&str>) -> Value {
        let (status, text) = self.request(method, path, body).await;
        rec_fetch(method, path, body, status, &text)
    }

    /// The hook's boot: from a fresh page, no active tab → create; from
    /// `?session=<id>`, the resume. Then the bind's GETs and the stream.
    async fn boot(&mut self, resume: Option<&str>) {
        let created = match resume {
            None => {
                let tabs = self.fetch("GET", "/api/sessions/open-tabs", None).await;
                self.boot.push(tabs);
                self.fetch("POST", "/api/sessions", Some("{}")).await
            }
            Some(id) => {
                let body = json!({ "resume": id }).to_string();
                self.fetch("POST", "/api/sessions", Some(&body)).await
            }
        };
        let body: Value = serde_json::from_str(created["response"].as_str().unwrap()).unwrap();
        self.id = body["id"].as_str().expect("a session id").to_owned();
        self.boot.push(created);
        let id = self.id.clone();
        // The CLI starts with the session. Whether its init lands before the
        // hook's stream opens (in the replay) or after (live) is a race; the
        // log takes the first.
        self.await_init().await;
        let fetches = self.bind_fetches().await;
        self.boot.extend(fetches);
        let sse = self
            .open_sse(&format!("/api/sessions/{id}/stream?tail=20&tabId={TAB_ID}"))
            .await;
        self.sse = Some(sse);
    }

    async fn open_sse(&self, path: &str) -> Sse {
        let req = hyper::Request::get(format!("{}{path}", self.base))
            .body(Full::new(Bytes::new()))
            .unwrap();
        let resp = self.c.request(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        Sse {
            body: resp.into_body(),
            buf: String::new(),
        }
    }

    /// Read events (logging each, with the requests the hook makes for it)
    /// until one matches `pred`, then until the stream is quiet.
    async fn until(&mut self, what: &str, pred: impl Fn(&Value) -> bool) {
        let start = Instant::now();
        loop {
            let left = Duration::from_secs(60).saturating_sub(start.elapsed());
            let data = self
                .sse
                .as_mut()
                .unwrap()
                .next(left)
                .await
                .unwrap_or_else(|| {
                    let tail: Vec<&str> = self
                        .steps
                        .iter()
                        .rev()
                        .take(8)
                        .filter_map(|s| s["data"].as_str())
                        .collect();
                    panic!(
                        "no {what} on the stream in 60 s; the last events:\n{}",
                        tail.join("\n")
                    )
                });
            let ev: Value = serde_json::from_str(&data).unwrap();
            self.event(data).await;
            if pred(&ev) {
                break;
            }
        }
        self.settle().await;
    }

    /// `refreshSessions()`'s two GETs.
    async fn refresh_sessions(&self) -> Vec<Value> {
        vec![
            self.fetch("GET", "/api/sessions", None).await,
            self.fetch("GET", "/api/sessions/all?limit=25", None).await,
        ]
    }

    /// The boot's stream: the replay, then the live tail the subscribe
    /// sends (through the hook's `holder_changed` and the last `ready`).
    async fn booted(&mut self) {
        self.until("the holder", is("holder_changed")).await;
    }

    /// A successful turn: through its `result`, `idle` and the plan usage
    /// the server asks the CLI for after it (the last thing it sends).
    async fn turn_end(&mut self) {
        self.until("the plan usage", is("plan_usage")).await;
    }

    /// Log events until none comes for [`SETTLE`].
    async fn settle(&mut self) {
        while let Some(data) = self.sse.as_mut().unwrap().next(SETTLE).await {
            self.event(data).await;
        }
    }

    /// Before a step that isn't an SSE event (an action, a stream's
    /// `error` or `open`, the poll, the scenario's end): when checking
    /// against the committed log, wait (up to [`EXPECTED_WAIT`] each) for
    /// every event it has before that step, then for the quiet window again
    /// if any came. On a slow machine (CI's macOS runners) an event could
    /// come more than [`SETTLE`] after the one before, and then landed after
    /// the step. Waiting here, not at the end of [`Driver::until`], lets a
    /// scenario open a gate or another tab's stream first: the events those
    /// release are in the log before the next step too. An event the log
    /// doesn't have is still logged where it comes, and the comparison
    /// fails as it did.
    async fn pace(&mut self) {
        let mut came = false;
        while let Some(expected) = &self.expected
            && expected.get(self.steps.len()) == Some(&true)
        {
            let Some(sse) = self.sse.as_mut() else { break };
            match sse.next(EXPECTED_WAIT).await {
                Some(data) => {
                    self.event(data).await;
                    came = true;
                }
                // The server sends something else: the comparison shows it.
                None => {
                    eprintln!(
                        "step {}: the committed log has an event here, none came in {} s",
                        self.steps.len(),
                        EXPECTED_WAIT.as_secs()
                    );
                    self.expected = None;
                }
            }
        }
        if came {
            self.settle().await;
        }
    }

    /// One SSE message, with the requests the hook makes on it.
    async fn event(&mut self, data: String) {
        let ev: Value = serde_json::from_str(&data).unwrap();
        let mut step = Map::new();
        step.insert("dt".into(), json!(DT_EVENT));
        step.insert("data".into(), json!(data));
        let mut fetches = Vec::new();
        if ev["type"] == "replay_done" {
            let path = format!("/api/sessions/{}/pending-prompts", self.id);
            fetches.push(self.fetch("GET", &path, None).await);
        }
        // `result`: `refreshSessions()` repaints the other tabs' dots. With a
        // prompt queued, the server drains it into the next turn at once,
        // and whether the list says `idle` or `running` is a race (in the
        // browser too): the log takes the replies once the drained turn is
        // running, on the `result` step all the same.
        if sdk_result(&ev) {
            // An interrupted turn holds the queue: nothing drains.
            if self.queued > 0 && ev["message"]["subtype"] == "success" {
                self.deferred = Some(self.steps.len());
            } else {
                fetches.extend(self.refresh_sessions().await);
            }
        }
        if ev["type"] == "queue:updated" {
            self.queued = ev["queue"].as_array().map_or(0, Vec::len);
        }
        if ev["type"] == "turn_status"
            && ev["status"] == "running"
            && let Some(i) = self.deferred.take()
        {
            let replies = self.refresh_sessions().await;
            self.steps[i]["fetches"] = json!(replies);
        }
        if ev["type"] == "plan_approval_request" {
            self.plan_request = ev["requestId"].as_str().map(str::to_owned);
        }
        if !fetches.is_empty() {
            step.insert("fetches".into(), json!(fetches));
        }
        self.push_step(Value::Object(step));
    }

    /// A hook action whose requests are `reqs` (method, path, body).
    async fn action(&mut self, name: &str, args: Value, reqs: &[(&str, String, Option<String>)]) {
        self.pace().await;
        let mut fetches = Vec::new();
        for (m, p, b) in reqs {
            fetches.push(self.fetch(m, p, b.as_deref()).await);
        }
        self.push_step(json!({
            "dt": DT_ACTION,
            "action": name,
            "args": args,
            "fetches": fetches,
        }));
    }

    fn next_uuid(&mut self) -> String {
        self.uuids += 1;
        format!("00000000-0000-4000-8000-{:012}", self.uuids)
    }

    /// `send(text)`: the optimistic bubble's uuid goes with the POST.
    async fn send(&mut self, text: &str) {
        let uuid = self.next_uuid();
        let body = json!({ "text": text, "uuid": uuid }).to_string();
        let path = format!("/api/sessions/{}/input", self.id);
        self.action("send", json!([text]), &[("POST", path, Some(body))])
            .await;
    }

    /// `send(text, undefined, { asSlashCommand: true })`: no optimistic
    /// bubble, `slash: true` on the POST.
    async fn send_slash(&mut self, text: &str) {
        let uuid = self.next_uuid();
        let body = json!({ "text": text, "uuid": uuid, "slash": true }).to_string();
        let path = format!("/api/sessions/{}/input", self.id);
        let args = json!([text, null, {"asSlashCommand": true}]);
        self.action("send", args, &[("POST", path, Some(body))])
            .await;
    }

    /// The connection drops and the browser's `EventSource` retries on its
    /// own (`onerror` with `readyState` CONNECTING, then `onopen` on the
    /// same source): a new stream on the same URL, which replays the
    /// window.
    async fn reconnect(&mut self) {
        self.pace().await;
        self.push_step(json!({ "dt": DT_EVENT, "es": "error", "readyState": 0 }));
        drop(self.sse.take());
        // The server sees the old subscriber go before the new one comes.
        tokio::time::sleep(SETTLE).await;
        let sse = self
            .open_sse(&format!(
                "/api/sessions/{}/stream?tail=20&tabId={TAB_ID}",
                self.id
            ))
            .await;
        self.sse = Some(sse);
        self.push_step(json!({ "dt": DT_ACTION, "es": "open" }));
    }

    /// The browser gives up on the stream (`onerror` with `readyState`
    /// CLOSED): the hook's recovery timer rebinds after its backoff
    /// (`streamRecoveryDelayMs`: 1 s, doubling with each failure since the
    /// last `onopen`), which GETs the advisor and opens a new `EventSource`,
    /// and its `onopen` rebuilds the transcript from the replay. The first
    /// `failed` rebinds fail as well (their stream's `onerror`, CLOSED,
    /// before any `onopen`: the server answered the stream with an error),
    /// so each waits twice as long as the one before.
    async fn recover(&mut self, failed: u32) {
        self.pace().await;
        self.push_step(json!({ "dt": DT_EVENT, "es": "error", "readyState": 2 }));
        drop(self.sse.take());
        tokio::time::sleep(SETTLE).await;
        let advisor = format!("/api/sessions/{}/advisor", self.id);
        for attempt in 0..=failed {
            let f = self.fetch("GET", &advisor, None).await;
            self.push_step(json!({ "dt": 1000_i64 << attempt, "fetches": [f] }));
            if attempt < failed {
                self.push_step(json!({ "dt": DT_EVENT, "es": "error", "readyState": 2 }));
            }
        }
        let sse = self
            .open_sse(&format!(
                "/api/sessions/{}/stream?tail=20&tabId={TAB_ID}",
                self.id
            ))
            .await;
        self.sse = Some(sse);
        self.push_step(json!({ "dt": DT_EVENT, "es": "open" }));
    }

    /// Wait (a step with no input) until the hook's 30 s poll fires, with
    /// the requests it makes then: `refreshSessions()` when the hook has a
    /// turn in flight or the list it holds shows a session running (the
    /// scenario says), else none.
    async fn poll(&mut self, refreshes: bool) {
        self.pace().await;
        let dt = self.next_poll - self.clock;
        let mut step = json!({ "dt": dt });
        if refreshes {
            step["fetches"] = json!(self.refresh_sessions().await);
        }
        self.next_poll += 30_000;
        self.push_step(step);
    }

    /// Wait for the CLI's init on the current session, off the log: a
    /// probe stream (no tab id, so no holder) reads until the init, then
    /// until the applied effort the server asks the CLI for once it has the
    /// init's model (`effort_applied`, live or in the probe's own snapshot),
    /// then until the stream is quiet. Both then land in the replay of the
    /// hook's stream, never live (that is a race, which the log pins). Quiet
    /// alone wasn't enough: on a slow machine the CLI's `get_settings`
    /// reply came more than [`SETTLE`] after the init, so the hook's
    /// snapshot had no effort and it came live after the last `ready`.
    async fn await_init(&mut self) {
        let id = self.id.clone();
        let mut probe = self.open_sse(&format!("/api/sessions/{id}/stream")).await;
        let start = Instant::now();
        for (what, needle) in [
            ("the CLI's init", r#""subtype":"init""#),
            ("the applied effort", r#""type":"effort_applied""#),
        ] {
            loop {
                let left = Duration::from_secs(60).saturating_sub(start.elapsed());
                let data = probe
                    .next(left)
                    .await
                    .unwrap_or_else(|| panic!("{what} in 60 s"));
                if data.contains(needle) {
                    break;
                }
            }
        }
        while probe.next(SETTLE).await.is_some() {}
    }

    /// The GETs that follow a bind: `bindToSession`'s advisor, then
    /// `refreshSessions()`' two, then the per-session effects' two.
    async fn bind_fetches(&self) -> Vec<Value> {
        let id = &self.id;
        let mut out = Vec::new();
        for path in [
            format!("/api/sessions/{id}/advisor"),
            "/api/sessions".to_owned(),
            "/api/sessions/all?limit=25".to_owned(),
            format!("/api/sessions/{id}/suggested-messages"),
            format!("/api/sessions/{id}/goal-messages"),
        ] {
            out.push(self.fetch("GET", &path, None).await);
        }
        out
    }

    /// The hook's stream on the current session, and its `onopen`.
    async fn open_stream(&mut self) {
        let sse = self
            .open_sse(&format!(
                "/api/sessions/{}/stream?tail=20&tabId={TAB_ID}",
                self.id
            ))
            .await;
        self.sse = Some(sse);
        self.push_step(json!({ "dt": DT_EVENT, "es": "open" }));
    }

    /// `createNewSession()`: the outgoing stream closes, the create, then
    /// the bind's GETs (the CLI's init first, as at boot), then the new
    /// stream opens.
    async fn create_new_session(&mut self) -> String {
        self.pace().await;
        drop(self.sse.take());
        let created = self.fetch("POST", "/api/sessions", Some("{}")).await;
        let body: Value = serde_json::from_str(created["response"].as_str().unwrap()).unwrap();
        self.id = body["id"].as_str().expect("a session id").to_owned();
        self.await_init().await;
        let mut fetches = vec![created];
        fetches.extend(self.bind_fetches().await);
        self.push_step(json!({
            "dt": DT_ACTION, "action": "createNewSession", "args": [], "fetches": fetches,
        }));
        self.open_stream().await;
        self.id.clone()
    }

    /// `switchSession(id)` to a live session: the outgoing stream closes,
    /// the wake POST, the bind's GETs, then the stream opens.
    async fn switch_session(&mut self, to: &str) {
        self.pace().await;
        drop(self.sse.take());
        let body = json!({ "resume": to }).to_string();
        let woke = self.fetch("POST", "/api/sessions", Some(&body)).await;
        self.id = to.to_owned();
        let mut fetches = vec![woke];
        fetches.extend(self.bind_fetches().await);
        self.push_step(json!({
            "dt": DT_ACTION, "action": "switchSession", "args": [to], "fetches": fetches,
        }));
        self.open_stream().await;
    }

    /// Let a turn blocked on `{"$wait_file": "$GATE/<name>"}` go on.
    fn open_gate(&self, name: &str) {
        std::fs::write(self.gates.join(name), "").unwrap();
    }

    /// Read up to the assistant message that holds tool call `id`, then let
    /// the CLI send the request it holds on the gate named `id`
    /// ([`ask_tool`]), so the message is on the stream first.
    async fn tool_call(&mut self, id: &str) {
        let call = id.to_owned();
        self.until("the tool call", move |e| {
            sdk_assistant(e)
                && e["message"]["message"]["content"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|b| b["id"] == call.as_str()))
        })
        .await;
        self.open_gate(id);
    }

    /// A `POST /api/sessions/<id>/<route>` action with a JSON body.
    async fn post(&mut self, name: &str, args: Value, route: &str, body: Option<Value>) {
        let path = format!("/api/sessions/{}/{route}", self.id);
        let body = body.map(|b| b.to_string());
        self.action(name, args, &[("POST", path, body)]).await;
    }

    async fn resolve_permission(&mut self, request_id: &str, decision: Value) {
        let body = json!({ "requestId": request_id, "decision": decision });
        self.post(
            "resolvePermission",
            json!([request_id, decision]),
            "permission",
            Some(body),
        )
        .await;
    }

    async fn submit_ask_answer(&mut self, request_id: &str, answers: Value) {
        let body = json!({ "requestId": request_id, "answers": answers });
        self.post(
            "submitAskAnswer",
            json!([request_id, answers]),
            "ask-answer",
            Some(body),
        )
        .await;
    }

    async fn resolve_elicitation(&mut self, request_id: &str, decision: Value) {
        let body = json!({ "requestId": request_id, "decision": decision });
        self.post(
            "resolveElicitation",
            json!([request_id, decision]),
            "elicitation",
            Some(body),
        )
        .await;
    }

    /// `requestRecap(origin)`.
    async fn request_recap(&mut self, origin: &str) {
        let body = json!({ "origin": origin });
        self.post("requestRecap", json!([origin]), "recap", Some(body))
            .await;
    }

    /// `send(text, images)`: an image without an `id` gets the next
    /// `crypto.randomUUID()` (before the message's own), and its 1-based
    /// position as the `ordinal`.
    async fn send_images(&mut self, text: &str, images: Value) {
        let normalized: Vec<Value> = images
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, img)| {
                let id = img
                    .get("id")
                    .cloned()
                    .unwrap_or_else(|| json!(self.next_uuid()));
                let ordinal = img.get("ordinal").cloned().unwrap_or(json!(i + 1));
                json!({"id": id, "ordinal": ordinal, "data": img["data"], "mediaType": img["mediaType"]})
            })
            .collect();
        let uuid = self.next_uuid();
        let body = json!({ "text": text, "images": normalized, "uuid": uuid }).to_string();
        let path = format!("/api/sessions/{}/input", self.id);
        self.action("send", json!([text, images]), &[("POST", path, Some(body))])
            .await;
    }

    async fn resolve_plan(&mut self, decision: Value) {
        let id = self.plan_request.clone().expect("a pending plan");
        let body = json!({ "requestId": id, "decision": decision });
        self.post("resolvePlan", json!([decision]), "plan", Some(body))
            .await;
    }
}

// ─────────────────────────────── normalization ───────────────────────────────

/// See the module doc.
struct Normalizer {
    paths: Vec<(String, String)>,
    ids: HashMap<String, String>,
    /// The recording's wall-clock window, in Unix ms.
    window: (i64, i64),
}

fn is_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A dashed v4-shaped UUID at `s[i..i + 36]`.
fn uuid_at(s: &str, i: usize) -> bool {
    let Some(t) = s.get(i..i + 36) else {
        return false;
    };
    t.char_indices().all(|(j, c)| match j {
        8 | 13 | 18 | 23 => c == '-',
        _ => c.is_ascii_digit() || ('a'..='f').contains(&c),
    })
}

fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

impl Normalizer {
    fn new(world: &World, window: (i64, i64)) -> Normalizer {
        let root = world.root.path().canonicalize().unwrap();
        let mut paths = Vec::new();
        let project = world.project.display().to_string();
        paths.push((project.clone(), "/work/proj".to_owned()));
        paths.push((sdk_project_dir_name(&project), "-work-proj".to_owned()));
        for (dir, to) in [
            (&world.config, "/home/u/.claude"),
            (&world.home, "/home/u/.claudius"),
        ] {
            let d = dir.canonicalize().unwrap_or_else(|_| dir.clone());
            paths.push((d.display().to_string(), to.to_owned()));
            paths.push((dir.display().to_string(), to.to_owned()));
        }
        paths.push((root.display().to_string(), "/tmp/world".to_owned()));
        paths.push((
            world.root.path().display().to_string(),
            "/tmp/world".to_owned(),
        ));
        // Longest first, so a path never loses its tail to its parent.
        paths.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
        paths.dedup();
        Normalizer {
            paths,
            ids: HashMap::new(),
            window,
        }
    }

    fn id(&mut self, raw: &str, dashed: bool) -> String {
        let n = self.ids.len() + 1;
        let v = self.ids.entry(raw.to_owned()).or_insert_with(|| {
            if dashed {
                format!("00000000-0000-4000-a000-{n:012}")
            } else {
                format!("0000000000004000a000{n:012}")
            }
        });
        v.clone()
    }

    fn text(&mut self, s: &str, clock: i64) -> String {
        let mut s = s.to_owned();
        for (from, to) in &self.paths {
            if s.contains(from.as_str()) {
                s = s.replace(from.as_str(), to);
            }
        }
        // Ids: dashed UUIDs, then 32-hex runs (`msg_<simple>`).
        let mut out = String::with_capacity(s.len());
        let b = s.as_bytes();
        let mut i = 0;
        while i < s.len() {
            let boundary = i == 0 || !word_byte(b[i - 1]);
            if boundary && uuid_at(&s, i) && !b.get(i + 36).copied().is_some_and(word_byte) {
                let raw = &s[i..i + 36];
                if raw.starts_with("00000000-0000-4000-8000-") {
                    out.push_str(raw);
                } else {
                    let to = self.id(raw, true);
                    out.push_str(&to);
                }
                i += 36;
                continue;
            }
            if s.is_char_boundary(i)
                && s.get(i..i + 32).is_some_and(is_hex)
                && !b.get(i + 32).copied().is_some_and(word_byte)
                && (i == 0 || !b[i - 1].is_ascii_hexdigit())
            {
                let raw = s[i..i + 32].to_owned();
                if raw.bytes().any(|c| c.is_ascii_alphabetic()) {
                    let to = self.id(&raw, false);
                    out.push_str(&to);
                    i += 32;
                    continue;
                }
            }
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        let s = out;
        // A whole ISO time inside the window.
        if let Ok(t) = chrono::DateTime::parse_from_rfc3339(&s)
            && s.ends_with('Z')
            && self.in_window(t.timestamp_millis())
        {
            return iso(clock);
        }
        s
    }

    fn in_window(&self, ms: i64) -> bool {
        ms >= self.window.0 && ms <= self.window.1
    }

    fn value(&mut self, v: &Value, clock: i64) -> Value {
        match v {
            Value::String(s) => Value::String(self.text(s, clock)),
            Value::Number(n) => match n.as_f64() {
                Some(f) if f.fract() == 0.0 && self.in_window(f as i64) => json!(clock),
                _ => v.clone(),
            },
            Value::Array(a) => Value::Array(a.iter().map(|x| self.value(x, clock)).collect()),
            Value::Object(o) => {
                let mut m = Map::new();
                for (k, x) in o {
                    let k = self.text(k, clock);
                    let x = self.value(x, clock);
                    m.insert(k, x);
                }
                Value::Object(m)
            }
            other => other.clone(),
        }
    }

    /// A JSON text (an SSE `data`, a request or reply body): normalized as a
    /// value and written back as `JSON.stringify` would; a body that isn't
    /// JSON as text.
    fn json_text(&mut self, t: &str, clock: i64) -> String {
        match serde_json::from_str::<Value>(t) {
            Ok(v) => claudius_agent::js::stringify(&self.value(&v, clock)),
            Err(_) => self.text(t, clock),
        }
    }

    fn fetch(&mut self, f: &Value, clock: i64) -> Value {
        let mut out = Map::new();
        for (k, v) in f.as_object().unwrap() {
            let v = match k.as_str() {
                "body" | "response" => json!(self.json_text(v.as_str().unwrap(), clock)),
                _ => self.value(v, clock),
            };
            out.insert(k.clone(), v);
        }
        Value::Object(out)
    }
}

fn iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

// ───────────────────────────────── scenarios ─────────────────────────────────

type Body<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>>;

struct Scenario {
    name: &'static str,
    /// The fake CLI's script; `$GATE` in it is a directory outside the
    /// project ([`Driver::open_gate`] creates files there).
    script: Value,
    /// A transcript on disk to resume (`?session=<RESUME_ID>`), as JSONL
    /// records for `(session id, project)`.
    resume: Option<fn(&str, &str) -> Vec<Value>>,
    /// Off the log, before the hook's page loads: a previous page's work on
    /// the session it leaves in `Driver::id`, which the hook then opens with
    /// `?session=<id>` (a reload).
    before: Option<for<'a> fn(&'a mut Driver) -> Body<'a>>,
    run: for<'a> fn(&'a mut Driver) -> Body<'a>,
}

/// A 1x1 PNG, base64.
const PNG_1PX: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";

/// The session a resume scenario's transcript belongs to.
const RESUME_ID: &str = "5e551017-0000-4000-8000-00000000f00d";

fn is(ty: &'static str) -> impl Fn(&Value) -> bool {
    move |e| e["type"] == ty
}

fn idle(e: &Value) -> bool {
    e["type"] == "turn_status" && e["status"] == "idle"
}

fn sdk_result(e: &Value) -> bool {
    e["type"] == "sdk" && e["message"]["type"] == "result"
}

/// A prompt's request is followed by the turn waiting on it.
fn needs_input(e: &Value) -> bool {
    e["type"] == "turn_status" && e["status"] == "needs_input"
}

/// An `sdk` message of type `ty`.
fn is_sdk(ty: &'static str) -> impl Fn(&Value) -> bool {
    move |e| e["type"] == "sdk" && e["message"]["type"] == ty
}

/// The `usage_snapshot` after the `n`th turn.
fn usage_after(e: &Value, n: u64) -> bool {
    e["type"] == "usage_snapshot" && e["usage"]["numTurns"] == n
}

fn sdk_assistant(e: &Value) -> bool {
    e["type"] == "sdk" && e["message"]["type"] == "assistant"
}

const USAGE: &str = r#"{"input_tokens": 12, "output_tokens": 7, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}"#;

fn usage() -> Value {
    serde_json::from_str(USAGE).unwrap()
}

/// An assistant message with fixed ids.
fn assistant(id: &str, content: Value) -> Value {
    sub_assistant(id, content, Value::Null)
}

/// A subagent's (or the main thread's, with `null`) assistant message.
fn sub_assistant(id: &str, content: Value, parent: Value) -> Value {
    json!({
        "type": "assistant",
        "uuid": format!("as-{id}"),
        "parent_tool_use_id": parent,
        "message": {
            "id": format!("msg_{id}"), "type": "message", "role": "assistant", "model": "claude-opus-4-5",
            "content": content, "stop_reason": null, "usage": usage(),
        },
    })
}

fn text(t: &str) -> Value {
    json!([{"type": "text", "text": t}])
}

fn tool_use(id: &str, name: &str, input: Value) -> Value {
    json!([{"type": "tool_use", "id": id, "name": name, "input": input}])
}

/// A `tool_result` user message.
fn tool_result(uuid: &str, id: &str, content: &str, is_error: bool) -> Value {
    json!({"type": "user", "uuid": uuid, "parent_tool_use_id": null,
           "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error}]}})
}

fn stream_event(n: u32, event: Value) -> Value {
    json!({"type": "stream_event", "uuid": format!("se-{n}"), "parent_tool_use_id": null, "event": event})
}

fn system(subtype: &str, uuid: &str, extra: Value) -> Value {
    let mut m = json!({"type": "system", "subtype": subtype, "uuid": uuid});
    for (k, v) in extra.as_object().unwrap() {
        m[k] = v.clone();
    }
    m
}

/// The tool call's permission round trip: once the hook has the assistant
/// message that holds the call (the gate named after the call, which
/// [`Driver::tool_call`] opens), the `can_use_tool` request.
fn ask_tool(id: &str, name: &str, input: Value) -> [Value; 2] {
    [
        json!({"$wait_file": format!("$GATE/{id}")}),
        json!({"$control": {"subtype": "can_use_tool", "tool_name": name, "input": input, "tool_use_id": id}}),
    ]
}

fn result_msg(text: &str) -> Value {
    json!({
        "subtype": "success", "is_error": false, "result": text, "duration_ms": 1500,
        "duration_api_ms": 1200, "num_turns": 1, "stop_reason": "end_turn", "total_cost_usd": 0.0123,
        "usage": usage(), "modelUsage": {}, "permission_denials": [],
    })
}

/// The request id of the newest logged event of type `ty`.
fn last_request(d: &Driver, ty: &str) -> String {
    d.steps
        .iter()
        .rev()
        .find_map(|s| {
            let ev: Value = serde_json::from_str(s["data"].as_str()?).ok()?;
            (ev["type"] == ty).then(|| ev["requestId"].as_str().unwrap().to_owned())
        })
        .unwrap_or_else(|| panic!("no {ty} logged"))
}

fn turn(matches: &str, steps: Vec<Value>, result: Value) -> Value {
    json!({"match": matches, "steps": steps, "result": result})
}

fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "acc-plain turn with streamed text",
            script: json!({"turns": [turn("hello", vec![
                stream_event(1, json!({"type": "message_start", "message": {"id": "msg_p1", "type": "message", "role": "assistant", "model": "claude-opus-4-5", "content": [], "usage": {"input_tokens": 12, "output_tokens": 1}}})),
                stream_event(2, json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})),
                stream_event(3, json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hello"}})),
                stream_event(4, json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": ", world."}})),
                stream_event(5, json!({"type": "content_block_stop", "index": 0})),
                assistant("p1", text("Hello, world.")),
                stream_event(6, json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 7}})),
                stream_event(7, json!({"type": "message_stop"})),
            ], result_msg("Hello, world."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("hello").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-tool use, permission allowed then denied",
            script: json!({"turns": [
                turn("list", [
                    vec![assistant("t1", tool_use("toolu_ls", "Bash", json!({"command": "ls"})))],
                    vec![json!({"$wait_file": "$GATE/toolu_ls"}), json!({"$control": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls"}, "tool_use_id": "toolu_ls",
                        "permission_suggestions": [{"type": "addRules", "behavior": "allow", "rules": [{"toolName": "Bash", "ruleContent": "ls:*"}], "destination": "localSettings"}]}})],
                    vec![tool_result("tr-1", "toolu_ls", "a.txt\nb.txt", false), assistant("t2", text("Two files."))],
                ].concat(), result_msg("Two files.")),
                turn("remove", [
                    vec![assistant("t3", tool_use("toolu_rm", "Bash", json!({"command": "rm a.txt"})))],
                    ask_tool("toolu_rm", "Bash", json!({"command": "rm a.txt"})).to_vec(),
                    vec![
                        tool_result("tr-2", "toolu_rm", "The user doesn't want to proceed with this tool use. The tool use was rejected.", true),
                        assistant("t4", text("Not removed.")),
                    ],
                ].concat(), result_msg("Not removed.")),
            ]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("list the files").await;
                    d.tool_call("toolu_ls").await;
                    d.until("the permission request", needs_input).await;
                    let id = last_request(d, "permission_request");
                    d.resolve_permission(&id, json!({"kind": "allow_once"}))
                        .await;
                    d.turn_end().await;
                    d.send("remove a.txt").await;
                    d.tool_call("toolu_rm").await;
                    d.until("the permission request", needs_input).await;
                    let id = last_request(d, "permission_request");
                    d.resolve_permission(&id, json!({"kind": "deny"})).await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-thinking, streamed",
            script: json!({"turns": [turn("think", vec![
                stream_event(1, json!({"type": "message_start", "message": {"id": "msg_th1", "type": "message", "role": "assistant", "model": "claude-opus-4-5", "content": [], "usage": {"input_tokens": 12, "output_tokens": 1}}})),
                stream_event(2, json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}})),
                stream_event(3, json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "Weighing the options"}})),
                stream_event(4, json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": " carefully."}})),
                stream_event(5, json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "c2ln"}})),
                stream_event(6, json!({"type": "content_block_stop", "index": 0})),
                stream_event(7, json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}})),
                stream_event(8, json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Option B."}})),
                stream_event(9, json!({"type": "content_block_stop", "index": 1})),
                assistant("th1", json!([
                    {"type": "thinking", "thinking": "Weighing the options carefully.", "signature": "c2ln"},
                    {"type": "text", "text": "Option B."},
                ])),
                stream_event(10, json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 30}})),
                stream_event(11, json!({"type": "message_stop"})),
            ], result_msg("Option B."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("think about it").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-AskUserQuestion",
            script: json!({"turns": [turn("ask", [
                vec![assistant("q1", tool_use("toolu_ask", "AskUserQuestion", json!({"questions": [
                    {"question": "Which database?", "header": "DB", "multiSelect": false,
                     "options": [{"label": "Postgres", "description": "relational"}, {"label": "SQLite", "description": "embedded"}]},
                ]})))],
                ask_tool("toolu_ask", "AskUserQuestion", json!({"questions": [
                    {"question": "Which database?", "header": "DB", "multiSelect": false,
                     "options": [{"label": "Postgres", "description": "relational"}, {"label": "SQLite", "description": "embedded"}]},
                ]})).to_vec(),
                vec![
                    tool_result("tr-q", "toolu_ask", "User has answered your questions: \"Which database?\"=\"Postgres\".", false),
                    assistant("q2", text("Postgres it is.")),
                ],
            ].concat(), result_msg("Postgres it is."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("ask me which database").await;
                    d.tool_call("toolu_ask").await;
                    d.until("the question", needs_input).await;
                    let id = last_request(d, "ask_user_question");
                    d.submit_ask_answer(&id, json!([{"label": "Postgres"}]))
                        .await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-plan mode and plan approval",
            script: json!({"turns": [turn("plan", [
                vec![assistant("pl1", tool_use("toolu_plan", "ExitPlanMode", json!({"plan": "1. Read the code\n2. Fix the bug"})))],
                ask_tool("toolu_plan", "ExitPlanMode", json!({"plan": "1. Read the code\n2. Fix the bug"})).to_vec(),
                vec![
                    tool_result("tr-pl", "toolu_plan", "User has approved your plan. You can now start coding.", false),
                    assistant("pl2", text("Starting on the plan.")),
                ],
            ].concat(), result_msg("Starting on the plan."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.post(
                        "setPermissionMode",
                        json!(["plan"]),
                        "mode",
                        Some(json!({"mode": "plan"})),
                    )
                    .await;
                    d.until("the mode change", is("mode_changed")).await;
                    d.send("plan the fix").await;
                    d.tool_call("toolu_plan").await;
                    d.until("the plan", needs_input).await;
                    d.resolve_plan(json!({"kind": "accept"})).await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-queued prompt",
            // After each turn the server asks the CLI for the plan usage
            // (fire and forget) and broadcasts the answer, or
            // `plan_usage_unavailable`, when it comes, which races the
            // queue's drain into the next turn: no answer, so no race.
            script: json!({"control": {"get_usage": {"$no_reply": true}}, "turns": [
                turn("first", vec![
                    assistant("qa1", text("Working on the first.")),
                    json!({"$wait_file": "$GATE/first"}),
                ], result_msg("Working on the first.")),
                turn("second", vec![
                    json!({"$wait_file": "$GATE/second"}),
                    assistant("qa2", text("Second done.")),
                ], result_msg("Second done.")),
            ]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("first task").await;
                    d.until("the first reply", sdk_assistant).await;
                    d.send("second task").await;
                    d.until("the queue", is("queue:updated")).await;
                    d.open_gate("first");
                    // The first turn's end drains the queue into the second,
                    // which holds until the `result`'s refresh is answered.
                    d.until("the drained turn", |e| {
                        e["type"] == "turn_status" && e["status"] == "running"
                    })
                    .await;
                    d.open_gate("second");
                    d.until("the second turn's usage", |e| usage_after(e, 2))
                        .await;
                })
            },
        },
        Scenario {
            name: "acc-interrupt holds the queue",
            script: json!({
                "control": {"interrupt": {"$response": {"still_queued": []}, "$emit": [
                    {"type": "result", "subtype": "error_during_execution", "is_error": true, "duration_ms": 900,
                     "duration_api_ms": 800, "num_turns": 1, "stop_reason": null, "total_cost_usd": 0.004,
                     "usage": usage(), "modelUsage": {}, "permission_denials": [], "errors": ["Request was aborted."]},
                ]}},
                "turns": [turn("long", vec![assistant("in1", text("Starting a long job."))], json!(false))],
            }),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("long job").await;
                    d.until("the reply", sdk_assistant).await;
                    d.send("after that").await;
                    d.until("the queue", is("queue:updated")).await;
                    d.post("interrupt", json!([]), "interrupt", None).await;
                    // An aborted turn: no plan usage after it.
                    d.until("the turn's usage", |e| usage_after(e, 1)).await;
                })
            },
        },
        Scenario {
            name: "acc-subagent with its task events",
            script: json!({"turns": [turn("explore", vec![
                assistant("sa1", tool_use("toolu_task", "Task", json!({"description": "Explore the repo", "prompt": "List the modules", "subagent_type": "Explore"}))),
                system("task_started", "ts-1", json!({"task_id": "task-1", "tool_use_id": "toolu_task", "description": "Explore the repo", "task_type": "local_agent", "subagent_type": "Explore", "prompt": "List the modules"})),
                sub_assistant("sa2", tool_use("toolu_sub_read", "Read", json!({"file_path": "/work/proj/README.md"})), json!("toolu_task")),
                json!({"type": "user", "uuid": "tr-sub", "parent_tool_use_id": "toolu_task",
                       "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_sub_read", "content": "# Proj", "is_error": false}]}}),
                system("task_progress", "tp-1", json!({"task_id": "task-1", "tool_use_id": "toolu_task", "description": "Reading files", "usage": {"total_tokens": 1200, "tool_uses": 1, "duration_ms": 2000}, "last_tool_name": "Read"})),
                sub_assistant("sa3", text("Two modules: core and server."), json!("toolu_task")),
                system("task_notification", "tn-1", json!({"task_id": "task-1", "tool_use_id": "toolu_task", "status": "completed", "summary": "Explored the repo", "usage": {"total_tokens": 2000, "tool_uses": 1, "duration_ms": 3000}})),
                tool_result("tr-task", "toolu_task", "Two modules: core and server.", false),
                assistant("sa4", text("The repo has two modules.")),
            ], result_msg("The repo has two modules."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("explore the repo").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-todos",
            script: json!({"turns": [turn("todo", vec![
                assistant("td1", tool_use("toolu_tw1", "TodoWrite", json!({"todos": [
                    {"content": "Read the code", "status": "in_progress", "activeForm": "Reading the code"},
                    {"content": "Fix the bug", "status": "pending", "activeForm": "Fixing the bug"},
                ]}))),
                tool_result("tr-tw1", "toolu_tw1", "Todos have been modified successfully.", false),
                assistant("td2", tool_use("toolu_tw2", "TodoWrite", json!({"todos": [
                    {"content": "Read the code", "status": "completed", "activeForm": "Reading the code"},
                    {"content": "Fix the bug", "status": "in_progress", "activeForm": "Fixing the bug"},
                ]}))),
                tool_result("tr-tw2", "toolu_tw2", "Todos have been modified successfully.", false),
                assistant("td3", text("Half way there.")),
            ], result_msg("Half way there."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("make a todo list").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-compaction",
            script: json!({"turns": [turn("/compact", vec![
                system("status", "st-1", json!({"status": "compacting"})),
                system("compact_boundary", "cb-1", json!({"compact_metadata": {"trigger": "manual", "pre_tokens": 120000, "post_tokens": 9000, "duration_ms": 4200}})),
                system("status", "st-2", json!({"status": null})),
                json!({"type": "user", "uuid": "cs-1", "parent_tool_use_id": null, "isSynthetic": true, "isCompactSummary": true,
                       "message": {"role": "user", "content": "This session is being continued from a previous conversation. Summary: we fixed the bug."}}),
            ], json!({"result": ""}))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send_slash("/compact").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-resume replays the transcript from disk",
            script: json!({"turns": [turn("again", vec![assistant("rs1", text("Picking up where we left off."))], result_msg("Picking up where we left off."))]}),
            resume: Some(|id, cwd| {
                let line = |uuid: &str, parent: Value, ts: &str, ty: &str, message: Value| {
                    json!({"type": ty, "uuid": uuid, "parentUuid": parent, "sessionId": id, "cwd": cwd,
                           "isSidechain": false, "userType": "external", "version": "2.1.300", "timestamp": ts, "message": message})
                };
                vec![
                    line(
                        "d0000001-0000-4000-8000-000000000001",
                        Value::Null,
                        "2026-03-04T05:06:07.000Z",
                        "user",
                        json!({"role": "user", "content": "What is in the repo?"}),
                    ),
                    line(
                        "d0000001-0000-4000-8000-000000000002",
                        json!("d0000001-0000-4000-8000-000000000001"),
                        "2026-03-04T05:06:09.000Z",
                        "assistant",
                        json!({"id": "msg_disk1", "type": "message", "role": "assistant", "model": "claude-opus-4-5",
                                "content": [{"type": "text", "text": "A Rust port of Claudius."}], "stop_reason": "end_turn", "usage": usage()}),
                    ),
                ]
            }),
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("again please").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-rate limit and an errored turn",
            script: json!({"turns": [turn("limit", vec![
                json!({"type": "rate_limit_event", "uuid": "rl-1", "rate_limit_info": {"status": "allowed_warning", "rateLimitType": "five_hour", "resetsAt": 1763318000, "utilization": 0.9}}),
                json!({"type": "rate_limit_event", "uuid": "rl-2", "rate_limit_info": {"status": "rejected", "rateLimitType": "five_hour", "resetsAt": 1763318000}}),
                json!({"type": "assistant", "uuid": "as-rl", "parent_tool_use_id": null, "error": "rate_limit",
                       "message": {"id": "msg_rl", "type": "message", "role": "assistant", "model": "<synthetic>",
                                   "content": [{"type": "text", "text": "You've hit your limit \u{b7} resets 3pm (America/New_York)"}],
                                   "stop_reason": "stop_sequence", "usage": {"input_tokens": 0, "output_tokens": 0}}}),
            ], json!({"subtype": "success", "is_error": true, "result": "You've hit your limit \u{b7} resets 3pm (America/New_York)",
                      "duration_ms": 300, "duration_api_ms": 0, "num_turns": 1, "stop_reason": "stop_sequence", "total_cost_usd": 0,
                      "usage": {"input_tokens": 0, "output_tokens": 0, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0},
                      "modelUsage": {}, "permission_denials": []}))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("hit the limit").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-model and mode changes",
            script: json!({"turns": [turn("which", vec![assistant("mm1", text("Sonnet here."))], result_msg("Sonnet here."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.post(
                        "setModel",
                        json!(["claude-sonnet-4-5"]),
                        "model",
                        Some(json!({"model": "claude-sonnet-4-5", "source": "picker"})),
                    )
                    .await;
                    d.until("the effort it applies", is("effort_applied")).await;
                    d.post(
                        "setPermissionMode",
                        json!(["acceptEdits"]),
                        "mode",
                        Some(json!({"mode": "acceptEdits"})),
                    )
                    .await;
                    d.until("the mode change", is("mode_changed")).await;
                    d.send("which model are you").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-reconnect mid-turn replays the window",
            script: json!({"turns": [turn("slow", vec![
                assistant("rc1", tool_use("toolu_sleep", "Bash", json!({"command": "sleep 5"}))),
                json!({"type": "tool_progress", "uuid": "tp-rc", "tool_use_id": "toolu_sleep", "tool_name": "Bash", "parent_tool_use_id": null, "elapsed_time_seconds": 2}),
                json!({"$wait_file": "$GATE/slow"}),
                tool_result("tr-rc", "toolu_sleep", "", false),
                assistant("rc2", text("Slept.")),
            ], result_msg("Slept."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("slow command").await;
                    d.until("the tool's progress", is_sdk("tool_progress"))
                        .await;
                    d.reconnect().await;
                    d.until("the replay's end", is("replay_done")).await;
                    d.open_gate("slow");
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-a closed stream is rebuilt from the replay",
            script: json!({"turns": [turn("build", vec![
                assistant("rb1", text("Building.")),
                json!({"$wait_file": "$GATE/build"}),
                assistant("rb2", text("Built.")),
            ], result_msg("Built."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("build it").await;
                    d.until("the reply", sdk_assistant).await;
                    d.recover(0).await;
                    d.until("the replay's end", is("replay_done")).await;
                    d.open_gate("build");
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-api retry, tool progress and a prompt suggestion",
            script: json!({"turns": [turn("test", vec![
                system("api_retry", "ar-1", json!({"attempt": 1, "max_retries": 10, "retry_delay_ms": 1200, "error_status": 529, "error": "overloaded"})),
                assistant("ar1", tool_use("toolu_test", "Bash", json!({"command": "cargo test", "description": "Run the tests"}))),
                json!({"type": "tool_progress", "uuid": "tp-1", "tool_use_id": "toolu_test", "tool_name": "Bash", "parent_tool_use_id": null, "elapsed_time_seconds": 1}),
                json!({"type": "tool_progress", "uuid": "tp-2", "tool_use_id": "toolu_test", "tool_name": "Bash", "parent_tool_use_id": null, "elapsed_time_seconds": 3}),
                tool_result("tr-test", "toolu_test", "test result: ok. 12 passed", false),
                assistant("ar2", text("All 12 tests pass.")),
                json!({"type": "prompt_suggestion", "uuid": "ps-1", "suggestion": "Commit the change"}),
            ], result_msg("All 12 tests pass."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("run the tests").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-the CLI dies mid-turn",
            script: json!({"turns": [turn("crash", vec![
                assistant("cr1", text("Starting.")),
                // The exit's error after the reply (the server reads the
                // reply and the exit on different tasks).
                json!({"$wait_file": "$GATE/crash"}),
                json!({"$stderr": "fatal: out of memory"}),
                json!({"$exit": 1}),
            ], json!(false))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("crash now").await;
                    d.until("the reply", sdk_assistant).await;
                    d.open_gate("crash");
                    // The exit's `error`, then the turn's end.
                    d.until("the turn's end", idle).await;
                })
            },
        },
        Scenario {
            name: "acc-another tab takes the session, then takeOver",
            script: json!({"turns": [turn("back", vec![assistant("tb1", text("Back with you."))], result_msg("Back with you."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    // Another tab opens the session and claims it (off the
                    // log: the hook only sees what its own stream says).
                    let other = "tab-other";
                    let path = format!("/api/sessions/{}/stream?tail=20&tabId={other}", d.id);
                    let mut theirs = d.open_sse(&path).await;
                    while theirs.next(SETTLE).await.is_some() {}
                    let holder = format!("/api/sessions/{}/holder", d.id);
                    let body = json!({ "tabId": other }).to_string();
                    let (st, _) = d.request("PATCH", &holder, Some(&body)).await;
                    assert_eq!(st, 200);
                    d.until("the other holder", is("holder_changed")).await;
                    // `takeOver()`.
                    let body = json!({ "tabId": TAB_ID }).to_string();
                    d.action("takeOver", json!([]), &[("PATCH", holder, Some(body))])
                        .await;
                    d.until("the holder back", is("holder_changed")).await;
                    d.send("back to you").await;
                    d.turn_end().await;
                    drop(theirs);
                })
            },
        },
        Scenario {
            name: "acc-goal",
            script: json!({"turns": [turn("Ship", vec![assistant("gl1", text("Working toward the goal."))], result_msg("Working toward the goal."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.post(
                        "setGoal",
                        json!(["Ship the release"]),
                        "goal",
                        Some(json!({"goal": "Ship the release"})),
                    )
                    .await;
                    d.until("the goal", is("goal_changed")).await;
                    d.settle().await;
                })
            },
        },
        // ───────────────────────────── U01s ─────────────────────────────
        Scenario {
            name: "acc-MCP elicitation, answered, then cancelled by the CLI",
            // An MCP server's tool asks the user through the CLI (the
            // `elicitation` control request): the hook answers the first;
            // the second the CLI withdraws (`control_cancel_request`), which
            // only `prompt_settled` takes off the hook's queue.
            script: json!({
                "init": {"mcp_servers": [{"name": "tracker", "status": "connected"}]},
                "turns": [
                    turn("file", [
                        vec![assistant("el1", tool_use("toolu_mcp", "mcp__tracker__create_issue", json!({"title": "Login fails on Safari"})))],
                        vec![json!({"$wait_file": "$GATE/toolu_mcp"}), json!({"$control": {"subtype": "elicitation", "mcp_server_name": "tracker",
                            "message": "Which project should the issue go to?", "mode": "form",
                            "requested_schema": {"type": "object", "properties": {"project": {"type": "string", "title": "Project", "enum": ["web", "api"]}}, "required": ["project"]}}})],
                        vec![tool_result("tr-mcp", "toolu_mcp", "Created TRK-12 in web.", false), assistant("el2", text("Filed TRK-12 in web."))],
                    ].concat(), result_msg("Filed TRK-12 in web.")),
                    turn("label", vec![
                        json!({"$send": {"subtype": "elicitation", "mcp_server_name": "tracker", "message": "Add a label?", "mode": "form",
                            "requested_schema": {"type": "object", "properties": {"label": {"type": "string"}}}}, "$id": "el_label"}),
                        json!({"$wait_file": "$GATE/cancel"}),
                        json!({"type": "control_cancel_request", "request_id": "el_label"}),
                        // The reply once the withdrawal has put the turn back
                        // to running (handled apart from the stream).
                        json!({"$wait_file": "$GATE/withdrawn"}),
                        assistant("el3", text("Left it without a label.")),
                    ], result_msg("Left it without a label.")),
                ],
            }),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("file an issue").await;
                    d.tool_call("toolu_mcp").await;
                    d.until("the elicitation", needs_input).await;
                    let id = last_request(d, "mcp_elicitation_request");
                    d.resolve_elicitation(
                        &id,
                        json!({"action": "accept", "content": {"project": "web"}}),
                    )
                    .await;
                    d.turn_end().await;
                    d.send("label it").await;
                    d.until("the elicitation", needs_input).await;
                    d.open_gate("cancel");
                    d.until("the turn running again", |e| {
                        e["type"] == "turn_status" && e["status"] == "running"
                    })
                    .await;
                    d.open_gate("withdrawn");
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-switchSession between two live sessions",
            // Each session's CLI loads the script: the first takes `alpha`,
            // the second `beta`.
            script: json!({"turns": [
                turn("alpha", vec![assistant("sw1", text("Alpha here."))], result_msg("Alpha here.")),
                turn("beta", vec![assistant("sw2", text("Beta here."))], result_msg("Beta here.")),
            ]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    let a = d.id.clone();
                    d.send("hello alpha").await;
                    d.turn_end().await;
                    let b = d.create_new_session().await;
                    d.booted().await;
                    d.send("hello beta").await;
                    d.turn_end().await;
                    d.switch_session(&a).await;
                    d.booted().await;
                    d.switch_session(&b).await;
                    d.booted().await;
                })
            },
        },
        Scenario {
            name: "acc-recap, then one inside the dedupe window",
            // The recap runs its own CLI (the same script) on a prompt that
            // quotes the transcript: its turn goes first, so the session's
            // own prompt (which it doesn't match) never takes it.
            script: json!({"turns": [
                turn("stepped away", vec![assistant("rp1", text("You were fixing the Safari login redirect; next, run the auth tests."))], result_msg("")),
                turn("login", vec![assistant("rp2", text("Fixed the login redirect."))], result_msg("Fixed the login redirect.")),
            ]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("fix the login redirect").await;
                    d.turn_end().await;
                    d.request_recap("manual").await;
                    d.until("the recap", is("session_recap")).await;
                    d.action("dismissRecap", json!([]), &[]).await;
                    d.request_recap("away").await;
                    d.until("the refusal", is("session_recap_error")).await;
                })
            },
        },
        Scenario {
            name: "acc-a failed /compact",
            script: json!({"turns": [turn("/compact", vec![
                system("status", "st-1", json!({"status": "compacting"})),
                system("status", "st-2", json!({"status": null})),
            ], json!({"subtype": "error_during_execution", "is_error": true, "result": "", "errors": ["Not enough messages to compact."]}))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send_slash("/compact").await;
                    // An errored turn: no plan usage after it.
                    d.until("the turn's usage", |e| usage_after(e, 1)).await;
                })
            },
        },
        Scenario {
            name: "acc-a reload mid-/compact, then interrupt",
            // The previous page sent `/compact`; this one loads while it
            // runs, so `slash_invoked` comes in the replay (before the turn
            // is known to run) and the hook tracks the compaction, which
            // the boundary settles before the interrupt ends the turn.
            script: json!({
                "control": {"interrupt": {"$response": {"still_queued": []}, "$emit": [
                    {"type": "result", "subtype": "error_during_execution", "is_error": true, "duration_ms": 900,
                     "duration_api_ms": 800, "num_turns": 1, "stop_reason": null, "total_cost_usd": 0.004,
                     "usage": usage(), "modelUsage": {}, "permission_denials": [], "errors": ["Request was aborted."]},
                ]}},
                "turns": [turn("/compact", vec![
                    system("status", "st-1", json!({"status": "compacting"})),
                    system("compact_boundary", "cb-1", json!({"compact_metadata": {"trigger": "manual", "pre_tokens": 80000, "post_tokens": 6000, "duration_ms": 3100}})),
                ], json!(false))],
            }),
            resume: None,
            before: Some(|d| {
                Box::pin(async move {
                    let (st, body) = d.request("POST", "/api/sessions", Some("{}")).await;
                    assert_eq!(st, 200);
                    let body: Value = serde_json::from_str(&body).unwrap();
                    d.id = body["id"].as_str().unwrap().to_owned();
                    d.await_init().await;
                    let path = format!("/api/sessions/{}/input", d.id);
                    let body = json!({"text": "/compact", "uuid": "c0ffee00-0000-4000-8000-000000000001", "slash": true});
                    let (st, _) = d.request("POST", &path, Some(&body.to_string())).await;
                    assert_eq!(st, 200);
                    let mut probe = d.open_sse(&format!("/api/sessions/{}/stream", d.id)).await;
                    while let Some(data) = probe.next(Duration::from_secs(60)).await {
                        if data.contains("compact_boundary") {
                            break;
                        }
                    }
                    while probe.next(SETTLE).await.is_some() {}
                })
            }),
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.post("interrupt", json!([]), "interrupt", None).await;
                    d.until("the turn's usage", |e| usage_after(e, 1)).await;
                })
            },
        },
        Scenario {
            name: "acc-background Bash, then KillBash",
            script: json!({"turns": [
                turn("serve", vec![
                    assistant("bg1", tool_use("toolu_bg", "Bash", json!({"command": "npm run dev", "run_in_background": true, "description": "Start the dev server"}))),
                    json!({"type": "user", "uuid": "tr-bg", "parent_tool_use_id": null,
                           "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_bg", "content": "Command running in background with ID: bash_1", "is_error": false}]},
                           "tool_use_result": {"stdout": "", "stderr": "", "interrupted": false, "isImage": false, "backgroundTaskId": "bash_1"}}),
                    system("task_started", "ts-bg", json!({"task_id": "bash_1", "tool_use_id": "toolu_bg", "description": "Start the dev server", "task_type": "local_bash", "is_backgrounded": true})),
                    assistant("bg2", text("The dev server is running.")),
                ], result_msg("The dev server is running.")),
                turn("stop", vec![
                    assistant("bg3", tool_use("toolu_kill", "KillBash", json!({"shell_id": "bash_1"}))),
                    tool_result("tr-kill", "toolu_kill", "Successfully killed shell: bash_1 (npm run dev)", false),
                    system("task_notification", "tn-bg", json!({"task_id": "bash_1", "tool_use_id": "toolu_bg", "status": "killed", "summary": "Start the dev server"})),
                    assistant("bg4", text("Stopped it.")),
                ], result_msg("Stopped it.")),
            ]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("serve the app").await;
                    d.turn_end().await;
                    d.send("stop the server").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-Cron and ScheduleWakeup loops",
            script: json!({"turns": [
                turn("watch", vec![
                    assistant("lp1", tool_use("toolu_cron", "CronCreate", json!({"cron": "*/5 * * * *", "prompt": "check the deploy", "recurring": true}))),
                    json!({"type": "user", "uuid": "tr-cron", "parent_tool_use_id": null,
                           "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_cron",
                               "content": "Scheduled recurring job 1545ddb6 (Every 5 minutes). Session-only (not written to disk, dies when Claude exits). Auto-expires after 7 days. Use CronDelete to cancel sooner.", "is_error": false}]},
                           "tool_use_result": {"id": "1545ddb6", "humanSchedule": "Every 5 minutes", "recurring": true, "nextFireAt": 1763300300000_i64}}),
                    assistant("lp2", tool_use("toolu_wake", "ScheduleWakeup", json!({"delaySeconds": 600, "reason": "wait for CI", "prompt": "check CI again"}))),
                    tool_result("tr-wake", "toolu_wake", "Wake-up scheduled in 600s.", false),
                    assistant("lp3", text("Watching the deploy and CI.")),
                ], result_msg("Watching the deploy and CI.")),
                turn("stop", vec![
                    assistant("lp4", tool_use("toolu_stop", "ScheduleWakeup", json!({"stop": true}))),
                    tool_result("tr-stop", "toolu_stop", "Stopped the loop.", false),
                    assistant("lp5", tool_use("toolu_del", "CronDelete", json!({"id": "1545ddb6"}))),
                    json!({"type": "user", "uuid": "tr-del", "parent_tool_use_id": null,
                           "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_del", "content": "Cancelled job 1545ddb6.", "is_error": false}]},
                           "tool_use_result": {"id": "1545ddb6", "endedLoopWakeup": true}}),
                    assistant("lp6", text("Both stopped.")),
                ], result_msg("Both stopped.")),
            ]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("watch the deploy").await;
                    d.turn_end().await;
                    d.send("stop watching").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-/clear (conversation_reset), then /model",
            // `/model` answers with a `local_command_output` the server reads
            // the new model from (`model_changed`, source `chat_command`).
            // The applied effort it then asks the CLI for (`get_settings`,
            // the second: the first follows the init) races the turn's end
            // and the plan usage after it (`get_usage`): the CLI answers it
            // once the hook has seen the turn's usage (the `effort` gate;
            // a 300 ms delay lost that race on a slow machine), and that
            // turn's (the third) plan usage never comes.
            script: json!({"control": {
                "get_settings": {"$sequence": [{"$before": []}, {"$before": [{"$wait_file": "$GATE/effort"}]}]},
                "get_usage": {"$sequence": [{"$before": []}, {"$before": []}, {"$no_reply": true}, {"$before": []}]},
            }, "turns": [
                turn("hello", vec![assistant("cl1", text("Hi."))], result_msg("Hi.")),
                turn("/clear", vec![
                    json!({"type": "conversation_reset", "uuid": "cr-1", "new_conversation_id": "c1ea0000-0000-4000-8000-000000000001",
                           "trigger": "clear", "user_message_uuid": "00000000-0000-4000-8000-000000000002", "timestamp": "2026-03-04T05:06:07.000Z"}),
                ], json!({"result": ""})),
                turn("/model", vec![
                    system("local_command_output", "lc-1", json!({"content": "Set model to claude-sonnet-4-5"})),
                ], json!({"result": ""})),
                turn("again", vec![assistant("cl2", text("Fresh start."))], result_msg("Fresh start.")),
            ]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("hello there").await;
                    d.turn_end().await;
                    d.send_slash("/clear").await;
                    d.turn_end().await;
                    d.send_slash("/model claude-sonnet-4-5").await;
                    d.until("the turn's usage", |e| usage_after(e, 3)).await;
                    d.open_gate("effort");
                    d.until("the applied effort", is("effort_applied")).await;
                    // The chat-command notice took a `randomUUID()`.
                    d.uuids += 1;
                    d.send("again please").await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-an image send",
            // The composer puts an `[Image #n]` token where the image goes;
            // the server inlines the image there (one without a token is
            // dropped, as in the TS).
            script: json!({"turns": [turn("what is in", vec![assistant("im1", text("A one-pixel PNG."))], result_msg("A one-pixel PNG."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send_images(
                        "what is in [Image #1]?",
                        json!([{"data": PNG_1PX, "mediaType": "image/png"}]),
                    )
                    .await;
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-a second recovery attempt waits longer",
            script: json!({"turns": [turn("build", vec![
                assistant("bo1", text("Building.")),
                json!({"$wait_file": "$GATE/build"}),
                assistant("bo2", text("Built.")),
            ], result_msg("Built."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("build it").await;
                    d.until("the reply", sdk_assistant).await;
                    // 1 s, failed; 2 s, open.
                    d.recover(1).await;
                    d.until("the replay's end", is("replay_done")).await;
                    // The `onopen` reset the count: the next outage starts
                    // over at 1 s.
                    d.recover(0).await;
                    d.until("the replay's end", is("replay_done")).await;
                    d.open_gate("build");
                    d.turn_end().await;
                })
            },
        },
        Scenario {
            name: "acc-the 30 s poll during a long turn",
            script: json!({"turns": [turn("migration", vec![
                assistant("lg1", text("Running the migration.")),
                json!({"$wait_file": "$GATE/migrate"}),
                assistant("lg2", text("Migrated.")),
            ], result_msg("Migrated."))]}),
            resume: None,
            before: None,
            run: |d| {
                Box::pin(async move {
                    d.booted().await;
                    d.send("run the migration").await;
                    d.until("the reply", sdk_assistant).await;
                    // A turn in flight: the poll refreshes the list, which
                    // says the session still runs.
                    d.poll(true).await;
                    d.open_gate("migrate");
                    d.turn_end().await;
                    // Idle, and nothing running in the list: no requests.
                    d.poll(false).await;
                })
            },
        },
    ]
}

/// [`World::new`] with the project's real path [`PROJECT_PATH_LEN`] long:
/// moved down a padding directory where the temp dir is shorter than the
/// recording Mac's (linux's `/tmp`). The resume scenario's transcript holds
/// the path in each line's `cwd`, and `/api/sessions/all` shows the file's
/// size, so a shorter path changed the log there.
fn world() -> World {
    let w = World::new();
    let len = w.project.as_os_str().len();
    if len == PROJECT_PATH_LEN {
        return w;
    }
    // `<root>/<pad>/project`: the padding directory adds `/<pad>`.
    assert!(
        len + 2 <= PROJECT_PATH_LEN,
        "the temp dir is too long for the recorded project path ({PROJECT_PATH_LEN} bytes): {}",
        w.project.display()
    );
    let pad = "p".repeat(PROJECT_PATH_LEN - len - 1);
    let project = w.project.parent().unwrap().join(pad).join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::remove_dir(&w.project).unwrap();
    let project = project.canonicalize().unwrap();
    assert_eq!(project.as_os_str().len(), PROJECT_PATH_LEN);
    World { project, ..w }
}

/// Run one scenario on a fresh world and server; its normalized log.
/// `expected`: the committed log's steps for it, when checking.
async fn record(sc: &Scenario, expected: Option<&Value>) -> Value {
    eprintln!("recording {}", sc.name);
    let world = world();
    let gates = world.root.path().join("gates");
    std::fs::create_dir_all(&gates).unwrap();
    let script = world.root.path().join("script.json");
    let text = sc
        .script
        .to_string()
        .replace("$GATE", &gates.display().to_string());
    std::fs::write(&script, text).unwrap();
    let script = script.display().to_string();
    let project = world.project.display().to_string();
    // The post-turn feedback nudge is a dice roll (5 %): off, in the user
    // settings the server reads (`~/.claude`, under the state home).
    let user = world.home.join(".claude");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("settings.json"), r#"{"feedbackSurveyRate": 0}"#).unwrap();
    if let Some(lines) = sc.resume {
        let dir = world
            .config
            .join("projects")
            .join(sdk_project_dir_name(&project));
        std::fs::create_dir_all(&dir).unwrap();
        let body: String = lines(RESUME_ID, &project)
            .iter()
            .map(|l| format!("{l}\n"))
            .collect();
        std::fs::write(dir.join(format!("{RESUME_ID}.jsonl")), body).unwrap();
    }
    let t0 = now_ms();
    let server = Server::spawn(
        &world,
        &[
            ("FAKE_CLAUDE_SCRIPT", script.as_str()),
            ("CLAUDIUS_UPDATER_DISABLED", "1"),
        ],
    );
    let mut d = Driver {
        c: Client::builder(TokioExecutor::new()).build(HttpConnector::new()),
        base: format!("http://127.0.0.1:{}", server.port),
        id: String::new(),
        sse: None,
        uuids: 0,
        boot: Vec::new(),
        steps: Vec::new(),
        plan_request: None,
        gates,
        queued: 0,
        deferred: None,
        clock: NOW,
        next_poll: NOW + 30_000,
        expected: expected
            .and_then(Value::as_array)
            .map(|steps| steps.iter().map(|st| st.get("data").is_some()).collect()),
    };
    let url = match (sc.resume, sc.before) {
        (Some(_), _) => {
            d.boot(Some(RESUME_ID)).await;
            format!("http://localhost:3000/?session={RESUME_ID}")
        }
        (None, Some(before)) => {
            before(&mut d).await;
            let id = d.id.clone();
            d.boot(Some(&id)).await;
            format!("http://localhost:3000/?session={id}")
        }
        (None, None) => {
            d.boot(None).await;
            "http://localhost:3000/".to_owned()
        }
    };
    // The boot's stream (a scenario may move to other sessions).
    let stream = format!("/api/sessions/{}/stream?tail=20&tabId={TAB_ID}", d.id);
    (sc.run)(&mut d).await;
    d.pace().await;
    assert!(d.deferred.is_none(), "{}: no drained turn ran", sc.name);
    let (boot, steps) = (std::mem::take(&mut d.boot), std::mem::take(&mut d.steps));
    drop(d);
    let t1 = now_ms();
    drop(server);

    let mut n = Normalizer::new(&world, (t0 - 60_000, t1 + 60_000));
    let url = n.text(&url, NOW);
    let boot: Vec<Value> = boot.iter().map(|f| n.fetch(f, NOW)).collect();
    let mut clock = NOW;
    let mut out = Vec::new();
    for st in &steps {
        clock += st["dt"].as_i64().unwrap();
        let mut m = Map::new();
        for (k, v) in st.as_object().unwrap() {
            let v = match k.as_str() {
                "data" => json!(n.json_text(v.as_str().unwrap(), clock)),
                "fetches" => json!(
                    v.as_array()
                        .unwrap()
                        .iter()
                        .map(|f| n.fetch(f, clock))
                        .collect::<Vec<_>>()
                ),
                "args" => n.value(v, clock),
                _ => v.clone(),
            };
            m.insert(k.clone(), v);
        }
        out.push(Value::Object(m));
    }
    let stream = n.text(&stream, NOW);
    json!({
        "name": sc.name,
        "url": url,
        "boot": boot,
        "stream": stream,
        "steps": out,
    })
}

/// Every scenario's log. `committed`: the log to check against (its steps
/// pace [`Driver::settle`]); `None` when recording.
async fn record_all(committed: Option<&Value>) -> Value {
    let mut out = Vec::new();
    for sc in scenarios() {
        let expected = committed
            .and_then(|c| c["scenarios"].as_array())
            .and_then(|all| all.iter().find(|s| s["name"] == sc.name))
            .map(|s| &s["steps"]);
        out.push(record(&sc, expected).await);
    }
    json!({ "tabId": TAB_ID, "now": NOW, "scenarios": out })
}

/// The log as written: pretty JSON with every non-ASCII character escaped.
fn write_text(v: &Value) -> String {
    let pretty = serde_json::to_string_pretty(v).unwrap();
    let mut out = String::with_capacity(pretty.len());
    for c in pretty.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for u in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    out.push('\n');
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_client_acceptance_log_is_what_the_server_sends() {
    let path = log_path();
    let recording = std::env::var("CLIENT_ACCEPTANCE_RECORD").as_deref() == Ok("1");
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    let committed = (!recording)
        .then(|| serde_json::from_str::<Value>(&want).ok())
        .flatten();
    let got = write_text(&record_all(committed.as_ref()).await);
    if recording {
        let again = write_text(&record_all(None).await);
        if got != again {
            let tmp = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
            let keep = tmp.join("client_acceptance_sse.run2.json");
            std::fs::write(&keep, &again).unwrap();
            std::fs::write(tmp.join("client_acceptance_sse.run1.json"), &got).unwrap();
            panic!("two recordings differ (both kept in {})", tmp.display());
        }
        std::fs::write(&path, &got).unwrap();
        return;
    }
    // The prompts left list the plans too, none here; the log is from before.
    let plans = r#",\"plans\":[]"#;
    assert!(got.contains(plans));
    let got = got.replace(plans, "");
    if got != want {
        let keep = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("client_acceptance_sse.fresh.json");
        std::fs::write(&keep, &got).unwrap();
        panic!(
            "the server's SSE / replies changed from {} (fresh copy in {}): re-record with rust/scripts/client-acceptance-record.sh\n{}",
            path.display(),
            keep.display(),
            first_difference(&want, &got)
        );
    }
}

/// Where the fresh log first parts from the committed one, for a failure
/// message a CI log can show: the scenario, the part (`url`, `boot`,
/// `stream`, `steps`) and index, the logged and the fresh entries from
/// there on (a few, so a reordering shows), and the first differing line of
/// the text with its neighbours.
fn first_difference(want: &str, got: &str) -> String {
    const SHOW: usize = 4;
    const CLIP: usize = 1500;
    let clip = |v: Option<&Value>| -> String {
        let s = v.map_or_else(|| "(none)".to_owned(), Value::to_string);
        if s.len() <= CLIP {
            return s;
        }
        let mut end = CLIP;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}… ({} bytes)", &s[..end], s.len())
    };
    let mut out = String::new();
    // The text: the first line that differs, with two lines either side.
    let (wl, gl): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    if let Some(i) = (0..wl.len().max(gl.len())).find(|&i| wl.get(i) != gl.get(i)) {
        out.push_str(&format!("first differing line: {}\n", i + 1));
        for j in i.saturating_sub(2)..(i + 3) {
            for (tag, lines) in [("want", &wl), ("got ", &gl)] {
                if let Some(l) = lines.get(j)
                    && (j == i || tag == "want")
                {
                    out.push_str(&format!("  {tag} {:>6}: {l}\n", j + 1));
                }
            }
        }
    }
    let (Ok(w), Ok(g)) = (
        serde_json::from_str::<Value>(want),
        serde_json::from_str::<Value>(got),
    ) else {
        out.push_str("(the committed log is not JSON)\n");
        return out;
    };
    let empty = Vec::new();
    let ws = w["scenarios"].as_array().unwrap_or(&empty);
    let gs = g["scenarios"].as_array().unwrap_or(&empty);
    if ws.len() != gs.len() {
        out.push_str(&format!(
            "{} scenarios logged, {} recorded\n",
            ws.len(),
            gs.len()
        ));
    }
    for (sw, sg) in ws.iter().zip(gs) {
        if sw == sg {
            continue;
        }
        out.push_str(&format!("first differing scenario: {}\n", sw["name"]));
        for part in ["name", "url", "stream", "boot", "steps"] {
            if sw[part] == sg[part] {
                continue;
            }
            let (Some(a), Some(b)) = (sw[part].as_array(), sg[part].as_array()) else {
                out.push_str(&format!(
                    "  {part}\n    want {}\n    got  {}\n",
                    clip(Some(&sw[part])),
                    clip(Some(&sg[part]))
                ));
                break;
            };
            let i = (0..a.len().max(b.len()))
                .find(|&i| a.get(i) != b.get(i))
                .unwrap_or(0);
            out.push_str(&format!(
                "  {part}[{i}] ({} logged, {} recorded); from there:\n",
                a.len(),
                b.len()
            ));
            for j in i..i + SHOW {
                if a.get(j).is_none() && b.get(j).is_none() {
                    break;
                }
                out.push_str(&format!(
                    "    want[{j}] {}\n    got [{j}] {}\n",
                    clip(a.get(j)),
                    clip(b.get(j))
                ));
            }
            break;
        }
        break;
    }
    out
}
