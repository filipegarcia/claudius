//! Replays `tests/fixtures/e2e_streams_golden.json` through `ChatState`
//! (U21e): the canned SSE streams the Playwright specs under `tests/e2e`
//! feed the chat, as the real `useSession` hook took them in.
//!
//! `rust/scripts/e2e-streams-golden.mjs` loads every spec that mocks the
//! chat's stream (`mockChatBackend`, imported or a copy, or its own
//! `text/event-stream` route) with stub `test` / `page` objects, runs each
//! test up to its chat's `goto`, then mounts the hook on that page and
//! answers its requests from the spec's routes, the way Playwright would,
//! with the browser's EventSource emulated (the body's events one `act()`
//! each, the end of the body, the reconnect 3 s later, until a reconnect
//! repeats the connection before it). Its record has
//! `client-session-golden.mjs`'s shape, and the replay here is
//! `client_session_golden.rs`'s: the prelude mounts a fresh `ChatState` on
//! the scenario's page URL and path and opens its first stream (unless
//! `noOpen`); each step moves the clock by `dt`, firing what falls due,
//! then delivers its input on stream `source` (an SSE message, or the
//! browser's `open` / `error` with its readyState), or nothing (a wait for
//! the hook's own rebuild). Every fetch an effect starts is answered with the
//! recorded reply at its position, except one recorded `pending` (a route
//! that never decides), which stays unanswered. After the prelude and each
//! step the snapshot, the fetches, the timer log, the window events, the
//! history writes, the console output, the streams and `sessionStorage`
//! must match.
//!
//! A scenario under `page.clock.setFixedTime()` (`fixedTime`) reads that
//! time from `Date` while its timers run on the step clock, as the hook's
//! did.
//!
//! A test is followed past its first chat load (U21e3): a reload or a
//! second chat `goto` is a scenario of its own (the test's `later`), mounted
//! at its `start` on a page loaded [`PAGE_LOAD_MS`] before, with the tab's
//! `sessionStorage` as the load before it left it (its `storage`). A
//! customization chat (U21e2) has the page's own fetch (`page`), which
//! [`customization_page`] reads as `app/customize/[id]/chat/page.tsx` does
//! to decide whether a chat mounts and with which `defaultCwd`; that must
//! agree with what the TS page did (`noChat`, `defaultCwd`). A chat whose
//! boot creates a real session on the e2e server (`noStream`) ends with its
//! prelude, the create left unanswered.
//!
//! A click on a chat page that calls a hook action (U21e4) is one more step
//! of that page's scenario (`action`, `args`), which [`hook_action`] runs
//! as `client_session_golden.rs` runs a lifecycle action. One that sends the
//! tab elsewhere (`location.assign`) is followed by the test's next load,
//! which must be on that URL.
//!
//! [`KNOWN`] lists the steps where the port is known to differ from the TS
//! (empty: every captured stream replays the same). The fixture also lists
//! every such spec with each test's scenario or the reason it can't be
//! captured; [`the_fixture_accounts_for_every_canned_stream_spec`] holds it
//! to the specs on disk, so a new one can't slip past without a re-record.

use std::collections::{BTreeSet, VecDeque};
use std::path::Path;

use claudius_client::FixedEnv;
use claudius_client::effect::{Effect, FetchOutcome, ReadyState, StreamId, TimerId};
use claudius_client::lifecycle::Mount;
use claudius_client::state::ChatState;
use claudius_core::js_string;
use serde_json::{Map, Value, json};

const FIXTURE: &str = "e2e_streams_golden.json";
const RECORD: &str = "node rust/scripts/e2e-streams-golden.mjs";
/// The recorder's page load: `performance.timeOrigin` is this long before
/// the chat mounts.
const PAGE_LOAD_MS: f64 = 5000.0;

fn fixture() -> Value {
    let path = format!("{}/tests/fixtures/{FIXTURE}", env!("CARGO_MANIFEST_DIR"));
    js_string::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Canonical JSON text: keys sorted, numbers as JS prints them.
fn canon(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let body: Vec<String> = keys
                .iter()
                .map(|k| format!("{}:{}", js_string::stringify(&json!(k)), canon(&m[*k])))
                .collect();
            format!("{{{}}}", body.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canon).collect::<Vec<_>>().join(",")),
        Value::Number(n) => claudius_agent::js::number_to_string(n.as_f64().unwrap()),
        v => js_string::stringify(v),
    }
}

fn list<'a>(step: &'a Value, key: &str) -> &'a [Value] {
    step.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The steps where the port is known to differ from the hook:
/// `(scenario, step, snapshot key, why)`. Each listed key must differ, and
/// nothing else in its step; the replay then carries on from the
/// recording's value. A difference found here is a parity bug: fix it in
/// `claudius-client`, or list it with the follow-up that will.
const KNOWN: &[(&str, usize, &str, &str)] = &[];

/// Where the recording predates a `use-session.ts` change of main's
/// 2026-12-20 merge that the port has followed (R14z1): `(scenario, what,
/// why)`, `what` a snapshot key or `"fetches"`. That scenario's replay
/// leaves `what` out, and it must differ in at least one of its steps (else
/// unlist it). The re-record (the last R14z1 subtask) empties this list;
/// until then each subtask checks its change against a scratch re-record.
const PREDATES: &[(&str, &str, &str)] = &[
    (
        "tests/e2e/cc-parity-2.1.321-fast-mode-label.spec.ts > fast mode already on \
         (SDK-reported, e.g. after a reload) shows the credits note",
        "fastMode",
        "CC 2.1.341 effectiveFastMode (R14z1b)",
    ),
    (
        "tests/e2e/sdk-update-0.3.219-fast-mode-disabled-reason.spec.ts > \
         fast_mode_disabled_reason (SDK 0.3.219) > cooldown toast and StatusLine chip show \
         the specific reason, not generic copy",
        "fastMode",
        "CC 2.1.341 effectiveFastMode (R14z1b)",
    ),
    (
        "tests/e2e/sdk-update-0.3.219-fast-mode-disabled-reason.spec.ts > \
         fast_mode_disabled_reason (SDK 0.3.219) > recovering to on clears the stale reason \
         from the chip tooltip",
        "fastMode",
        "CC 2.1.341 effectiveFastMode (R14z1b)",
    ),
    (
        "tests/e2e/cc-parity-2.1.323-model-needs-credits.spec.ts > a credits-only model gets \
         'needs usage credits' options, not a plan-window label",
        "messages",
        "CC 2.1.332 isRateLimitHitMessage (R14z1d)",
    ),
    (
        "tests/e2e/cc-parity-2.1.323-model-needs-credits.spec.ts > a seat that can't buy credits \
         is pointed at its admin",
        "messages",
        "CC 2.1.332 isRateLimitHitMessage (R14z1d)",
    ),
    (
        "tests/e2e/cc-parity-2.1.326-rate-limit-reset-and-hook-stop.spec.ts > CC 2.1.326 — \
         transcript pills > a usage-limit message whose reset has passed drops the upgrade hint",
        "messages",
        "CC 2.1.332 isRateLimitHitMessage (R14z1d)",
    ),
    (
        "tests/e2e/cc-parity-2.1.326-rate-limit-reset-and-hook-stop.spec.ts > \
         CC 2.1.326 — transcript pills > a hook that stops Claude is amber and a failed hook \
         shows its reason",
        "systemEntries",
        "CC 2.1.327 informational entries deduped by uuid (R14z1e)",
    ),
];
/// The keys `useSession` returns since main's 2026-12-20 merge (R14z1a),
/// which `e2e_streams_golden.json` predates: the replay leaves them
/// out while the recording has none of them. Unlist them with the re-record
/// that brings them (the last R14z1 subtask);
/// [`the_unrecorded_keys_are_not_in_the_fixture`] fails until then.
const UNRECORDED: &[&str] = &[
    "observedPromptCacheTtl",
    "promptCacheTouchedAt",
    "pendingBlockingPermission",
    "pendingBlockingPermissionCount",
    "pendingNonBlockingPermission",
    "spinnerVerbs",
    "cwdMarkers",
];

/// A timer the harness clock runs.
struct Armed {
    id: TimerId,
    due: f64,
    ms: f64,
    repeat: bool,
}

/// What one step did, in the recorder's shape.
#[derive(Default)]
struct Log {
    fetches: Vec<Value>,
    timers: Vec<Value>,
    window_events: Vec<Value>,
    history: Vec<Value>,
    logs: Vec<Value>,
    streams: Vec<Value>,
}

struct Harness<'f> {
    state: ChatState,
    env: FixedEnv,
    /// The step clock (`at`); `env.now` is the page's `Date`, the same
    /// unless the scenario pinned it.
    clock: f64,
    fixed: Option<f64>,
    timers: Vec<Armed>,
    /// The recorded fetches of the current step, answered in order.
    replies: &'f [Value],
    log: Log,
    data: String,
    at: String,
    /// The streams the machine opened, by the recorder's index.
    sources: Vec<StreamId>,
    /// The scenario's [`PREDATES`] entries, and those that differed.
    predates: Vec<&'static str>,
    predated: BTreeSet<&'static str>,
}

impl Harness<'_> {
    fn set_clock(&mut self, t: f64) {
        self.clock = t;
        self.env.now = self.fixed.unwrap_or(t);
    }

    fn run(&mut self, effects: Vec<Effect>) {
        let mut queue: VecDeque<Effect> = effects.into();
        while let Some(e) = queue.pop_front() {
            match e {
                Effect::Fetch(req) => {
                    let n = self.log.fetches.len();
                    let mut got = Map::new();
                    got.insert("method".into(), json!(req.method));
                    got.insert("url".into(), json!(req.url));
                    if !req.headers.is_empty() {
                        let h: Map<String, Value> = req
                            .headers
                            .iter()
                            .map(|(k, v)| ((*k).to_owned(), json!(v)))
                            .collect();
                        got.insert("headers".into(), Value::Object(h));
                    }
                    if let Some(b) = &req.body {
                        got.insert("body".into(), json!(b));
                    }
                    let Some(want) = self.replies.get(n) else {
                        panic!("{}: unrecorded fetch #{n}: {}", self.at, Value::Object(got));
                    };
                    let outcome = if want.get("pending").is_some() {
                        // A route that never answers: the hook waits for good.
                        got.insert("pending".into(), json!(true));
                        None
                    } else if let Some(r) = want.get("reject") {
                        got.insert("reject".into(), r.clone());
                        Some(FetchOutcome::Failed(r.as_str().unwrap().to_owned()))
                    } else {
                        let r = &want["response"];
                        got.insert("response".into(), r.clone());
                        Some(FetchOutcome::Response {
                            status: r["status"].as_u64().unwrap() as u16,
                            body: r["body"].as_str().unwrap().to_owned(),
                        })
                    };
                    self.log.fetches.push(Value::Object(got));
                    if let Some(outcome) = outcome {
                        queue.extend(self.state.fetch_settled(req.id, outcome, &mut self.env));
                    }
                }
                Effect::SetTimer { id, ms, repeat } => {
                    self.log.timers.push(json!({
                        "op": "set",
                        "id": id.0,
                        "kind": if repeat { "interval" } else { "timeout" },
                        "ms": claudius_client::types::num::to_value(ms),
                    }));
                    self.timers.push(Armed {
                        id,
                        due: self.clock + ms,
                        ms,
                        repeat,
                    });
                }
                Effect::ClearTimer { id } => {
                    self.log.timers.push(json!({ "op": "clear", "id": id.0 }));
                    self.timers.retain(|t| t.id != id);
                }
                Effect::WindowEvent { name, detail } => {
                    self.log
                        .window_events
                        .push(json!({ "type": name, "detail": detail }));
                }
                Effect::ReplaceUrl { url } => {
                    self.log
                        .history
                        .push(json!({ "op": "replaceState", "url": url }));
                }
                Effect::BadPayload { error } => {
                    self.log.logs.push(json!({
                        "level": "error",
                        "text": format!("bad SSE payload {error} {}", self.data),
                    }));
                }
                Effect::ConsoleWarn { text } => {
                    self.log.logs.push(json!({ "level": "warn", "text": text }));
                }
                Effect::UnhandledRejection { error } => {
                    self.log
                        .logs
                        .push(json!({ "level": "unhandledRejection", "text": error }));
                }
                Effect::OpenEventSource { id, url } => {
                    let es = self.sources.len();
                    self.sources.push(id);
                    self.log
                        .streams
                        .push(json!({ "op": "open", "es": es, "url": url }));
                }
                Effect::CloseEventSource { id } => {
                    let es = self.sources.iter().position(|s| *s == id).unwrap();
                    self.log.streams.push(json!({ "op": "close", "es": es }));
                }
                Effect::AssignUrl { url } => {
                    self.log.history.push(json!({ "op": "assign", "url": url }));
                }
                Effect::ActionResolved { action, .. } => {
                    panic!("{}: no action runs here, yet {action:?} resolved", self.at);
                }
            }
        }
    }

    /// Move the clock by `ms`, firing what falls due on the way.
    fn advance(&mut self, ms: f64) {
        let target = self.clock + ms;
        let next = |timers: &[Armed]| {
            (0..timers.len())
                .filter(|&i| timers[i].due <= target)
                .min_by(|&a, &b| {
                    let (a, b) = (&timers[a], &timers[b]);
                    a.due.total_cmp(&b.due).then(a.id.cmp(&b.id))
                })
        };
        while let Some(i) = next(&self.timers) {
            let id = self.timers[i].id;
            self.set_clock(self.timers[i].due);
            if self.timers[i].repeat {
                self.timers[i].due += self.timers[i].ms.max(1.0);
            } else {
                self.timers.remove(i);
            }
            self.log.timers.push(json!({ "op": "fire", "id": id.0 }));
            let fx = self.state.timer_fired(id, &mut self.env);
            self.run(fx);
        }
        self.set_clock(target);
    }

    /// The stream a step's input is for: `source`, else the newest.
    fn source(&self, step: &Value) -> StreamId {
        match step.get("source").and_then(Value::as_u64) {
            Some(i) => *self.sources.get(i as usize).unwrap_or_else(|| {
                panic!("{}: the hook's stream {i} was never opened here", self.at)
            }),
            None => *self.sources.last().expect("a stream is open"),
        }
    }

    /// Compare what the prelude or a step did with its record; `expected`
    /// is the whole recorded snapshot so far.
    fn check(
        &mut self,
        rec: &Value,
        expected: &mut Value,
        storage: &mut Value,
        known: &[&str],
        failures: &mut Vec<String>,
    ) {
        let at = self.at.clone();
        assert_eq!(self.clock, rec["at"].as_f64().unwrap(), "{at}: clock");
        if let Err(e) = self.state.check_message_index() {
            failures.push(format!("{at}: message index: {e}"));
        }
        for (k, v) in rec["state"].as_object().unwrap() {
            expected[k] = v.clone();
        }
        let d = diff_keys(
            &self.state.snapshot(),
            expected,
            known,
            &self.predates,
            &mut self.predated,
        );
        if !d.is_empty() {
            failures.push(format!("{at}: state differs\n{}", d.join("\n")));
            // The logs of a step whose state is off would only repeat it.
            self.log = Log::default();
            return;
        }
        if let Some(s) = rec.get("storage") {
            *storage = s.clone();
        }
        let got = Value::Object(
            self.env
                .storage
                .0
                .iter()
                .map(|(k, v)| (k.clone(), json!(v)))
                .collect(),
        );
        check_list(
            &at,
            "sessionStorage",
            &[got],
            std::slice::from_ref(storage),
            failures,
        );
        let log = std::mem::take(&mut self.log);
        for (what, got, key) in [
            ("fetches", &log.fetches, "fetches"),
            ("timers", &log.timers, "timers"),
            ("window events", &log.window_events, "windowEvents"),
            ("history", &log.history, "history"),
            ("logs", &log.logs, "logs"),
            ("streams", &log.streams, "streams"),
        ] {
            if let Some(p) = self.predates.iter().find(|p| **p == key) {
                let mut seen = Vec::new();
                check_list(&at, what, got, list(rec, key), &mut seen);
                if !seen.is_empty() {
                    self.predated.insert(p);
                }
                continue;
            }
            check_list(&at, what, got, list(rec, key), failures);
        }
    }
}

fn diff_keys(
    got: &Value,
    want: &Value,
    known: &[&str],
    predates: &[&'static str],
    predated: &mut BTreeSet<&'static str>,
) -> Vec<String> {
    let (g, w) = (got.as_object().unwrap(), want.as_object().unwrap());
    let mut out = Vec::new();
    for (k, wv) in w {
        let gv = g.get(k).cloned().unwrap_or(Value::Null);
        let same = canon(&gv) == canon(wv);
        if let Some(p) = predates.iter().find(|p| **p == k.as_str()) {
            if !same {
                predated.insert(p);
            }
        } else if known.contains(&k.as_str()) {
            if same {
                out.push(format!(
                    "  {k}: listed in KNOWN, but now matches (unlist it)"
                ));
            }
        } else if !same {
            out.push(format!(
                "  {k}:\n    got  {}\n    want {}",
                canon(&gv),
                canon(wv)
            ));
        }
    }
    for k in g
        .keys()
        .filter(|k| !w.contains_key(*k) && !UNRECORDED.contains(&k.as_str()))
    {
        out.push(format!("  {k}: not in the hook's state"));
    }
    out
}

fn check_list(at: &str, what: &str, got: &[Value], want: &[Value], failures: &mut Vec<String>) {
    let (g, w): (Vec<String>, Vec<String>) = (
        got.iter().map(canon).collect(),
        want.iter().map(canon).collect(),
    );
    if g != w {
        failures.push(format!(
            "{at}: {what} differ\n    got  {}\n    want {}",
            g.join("\n         "),
            w.join("\n         ")
        ));
    }
}

/// After a [`KNOWN`] step, carry on from the recording's value of the
/// listed cells, so later steps compare what they change themselves.
fn rebase(state: &ChatState, want: &Value, keys: &[&str]) -> ChatState {
    let mut s = state.clone();
    for k in keys {
        match *k {
            "messages" => s.messages = serde_json::from_value(want[*k].clone()).unwrap(),
            other => panic!("KNOWN key {other} can't be rebased"),
        }
    }
    s
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// The hook actions a spec's click calls between chat loads, as the
/// recorder's `BETWEEN_LOADS` maps them (U21e4): "Open anyway"
/// (SkippedSessionNotice.tsx:36-37, ChatSurface.tsx:2660-2664) is
/// `openSkippedBootSession` (use-session.ts:5639-5651).
fn hook_action(h: &mut Harness<'_>, action: &str, args: &[Value]) -> Vec<Effect> {
    assert!(args.is_empty(), "{}: {action} takes no arguments", h.at);
    match action {
        "openSkippedBootSession" => h.state.open_skipped_boot_session(&mut h.env),
        other => panic!("{}: the hook action {other} isn't modelled here", h.at),
    }
}

/// Where a step sent the tab with `location.assign`, if it did.
fn assigned(step: &Value) -> Option<&str> {
    list(step, "history")
        .iter()
        .find(|e| e["op"] == "assign")
        .map(|e| e["url"].as_str().unwrap())
}

/// `app/customize/[id]/chat/page.tsx` around a customization chat, from
/// its recorded fetch: the id is the path's second segment (page.tsx:33,
/// `pathSegment(pathname, 1)`), the page asks `GET /api/customizations/<id>`
/// (page.tsx:40); a 404 sends the router to `/customize` (page.tsx:43-45),
/// another failure shows an error (page.tsx:47, 51-53), and neither mounts a
/// chat; a record mounts ChatSurface with its `srcDir` as the cwd
/// (page.tsx:48-49, 60-61), which `useSession` takes as `defaultCwd`
/// (ChatSurface.tsx:249). Returns `None` when no chat mounts, else the
/// chat's `defaultCwd`. What the page did besides must match its record.
fn customization_page(
    sc: &Value,
    name: &str,
    failures: &mut Vec<String>,
) -> Option<Option<String>> {
    let at = format!("{name} / page");
    let pathname = sc["pathname"].as_str().unwrap();
    let seg = pathname.split('/').nth(2).unwrap_or_default();
    // `pathSegment` re-encodes the segment, which a plain id keeps as is.
    assert!(
        !seg.is_empty()
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
        "{at}: segment {seg:?} (only plain ids are modelled)"
    );
    let page = &sc["page"];
    let fetches = list(page, "fetches");
    let [fetch] = fetches else {
        panic!("{at}: {} fetches, not the page's one", fetches.len());
    };
    let got: Vec<Value> =
        [json!({ "method": "GET", "url": format!("/api/customizations/{seg}") })].into();
    let want: Vec<Value> = [json!({ "method": fetch["method"], "url": fetch["url"] })].into();
    check_list(&at, "fetches", &got, &want, failures);
    let mut history = Vec::new();
    let outcome = match fetch.get("response") {
        // A failed fetch: the error (page.tsx:51-53).
        None => None,
        Some(r) => match r["status"].as_u64().unwrap() {
            404 => {
                history.push(json!({ "op": "router.replace", "url": "/customize" }));
                None
            }
            200..=299 => match serde_json::from_str::<Value>(r["body"].as_str().unwrap()) {
                Ok(Value::Object(c)) => {
                    Some(c.get("srcDir").and_then(Value::as_str).map(str::to_owned))
                }
                // `res.json()` or `c.id` throws: the error.
                _ => None,
            },
            _ => None,
        },
    };
    check_list(&at, "history", &history, list(page, "history"), failures);
    for key in ["timers", "windowEvents", "logs", "streams"] {
        check_list(&at, key, &[], list(page, key), failures);
    }
    outcome
}

/// Replay one scenario; its failures go to `failures`. Returns its step count
/// and the [`KNOWN`] entries it met.
fn replay(fx: &Value, sc: &Value, tab: &str, failures: &mut Vec<String>) -> (usize, usize) {
    let name = sc["name"].as_str().unwrap();
    let default_cwd = if sc.get("page").is_some() {
        let chat = customization_page(sc, name, failures);
        if chat.is_some() == flag(sc, "noChat") {
            let mounts = chat.is_some();
            failures.push(format!("{name}: the page mounts a chat: {mounts}"));
            return (0, 0);
        }
        let Some(cwd) = chat else {
            // No chat: nothing of the hook's to replay.
            assert!(sc.get("prelude").is_none(), "{name}");
            return (0, 0);
        };
        if cwd.as_deref() != sc.get("defaultCwd").and_then(Value::as_str) {
            failures.push(format!(
                "{name}: the page hands the chat defaultCwd {cwd:?}, the hook got {}",
                sc.get("defaultCwd").unwrap_or(&Value::Null)
            ));
        }
        cwd
    } else {
        // A workspace chat: ChatSurface.tsx:249 passes `null`.
        assert!(
            sc.get("defaultCwd").is_none() && !flag(sc, "noChat"),
            "{name}"
        );
        None
    };
    let prelude = &sc["prelude"];
    let no_stream = flag(sc, "noStream");
    match prelude.get("eventSource").and_then(Value::as_str) {
        Some(url) => assert_eq!(url.split("tabId=").nth(1), Some(tab), "{name}"),
        None => assert!(no_stream, "{name}: no stream, yet not `noStream`"),
    }
    // A later load mounts at its own `start`.
    let start = sc
        .get("start")
        .and_then(Value::as_f64)
        .unwrap_or_else(|| fx["now"].as_f64().unwrap());
    let fixed = sc.get("fixedTime").and_then(Value::as_f64);
    let mut env = FixedEnv::new(fixed.unwrap_or(start));
    let mut storage = json!({});
    if let Some(preset) = sc.get("storage").and_then(Value::as_object) {
        for (k, v) in preset {
            env.storage
                .0
                .insert(k.clone(), v.as_str().unwrap().to_owned());
        }
        storage = Value::Object(preset.clone());
    }
    let mut state = ChatState::new(tab.to_owned());
    state.set_message_index_tail(0);
    state.default_cwd = default_cwd;
    state.pathname = Some(sc["pathname"].as_str().unwrap().to_owned());
    let mut h = Harness {
        state,
        env,
        clock: start,
        fixed,
        timers: Vec::new(),
        replies: list(prelude, "fetches"),
        log: Log::default(),
        data: String::new(),
        at: format!("{name} / prelude"),
        sources: Vec::new(),
        predates: PREDATES
            .iter()
            .filter(|(s, _, _)| *s == name)
            .map(|(_, k, _)| *k)
            .collect(),
        predated: BTreeSet::new(),
    };
    let fx_mount = h.state.mount(
        Mount {
            href: sc["url"].as_str().unwrap(),
            // The recorder's `performance.timeOrigin`.
            page_load: start - PAGE_LOAD_MS,
        },
        &mut h.env,
    );
    h.run(fx_mount);
    let no_open = sc.get("noOpen").and_then(Value::as_bool).unwrap_or(false);
    if let (Some(&es), false) = (h.sources.last(), no_open) {
        let fx_open = h.state.event_source_open(es, &mut h.env);
        h.run(fx_open);
    }
    assert_eq!(
        h.env.uuids,
        prelude["uuids"].as_u64().unwrap(),
        "{name}: uuids"
    );
    let mut expected = json!({});
    h.check(prelude, &mut expected, &mut storage, &[], failures);

    let mut known_seen = 0;
    let steps = sc["steps"].as_array().unwrap();
    // The real session's create is the last thing a `noStream` chat does.
    assert!(
        !no_stream || steps.is_empty(),
        "{name}: steps after `noStream`"
    );
    for (i, step) in steps.iter().enumerate() {
        let input = step
            .get("data")
            .or_else(|| step.get("es"))
            .or_else(|| step.get("action"))
            .map_or_else(|| "wait".to_owned(), canon);
        h.at = format!(
            "{name} / step {i} ({})",
            input.chars().take(80).collect::<String>()
        );
        h.replies = list(step, "fetches");
        h.log = Log::default();
        h.data = step
            .get("data")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        h.advance(step["dt"].as_f64().unwrap());
        if let Some(data) = step.get("data").and_then(Value::as_str) {
            let es = h.source(step);
            let fx = h.state.event_source_message(es, data, &mut h.env);
            h.run(fx);
        } else if let Some(kind) = step.get("es").and_then(Value::as_str) {
            let es = h.source(step);
            let fx = match kind {
                "open" => h.state.event_source_open(es, &mut h.env),
                "error" => {
                    let rs = match step["readyState"].as_u64().unwrap() {
                        0 => ReadyState::Connecting,
                        1 => ReadyState::Open,
                        _ => ReadyState::Closed,
                    };
                    h.state.event_source_error(es, rs, &mut h.env)
                }
                other => panic!("{}: es {other}", h.at),
            };
            h.run(fx);
        } else if let Some(action) = step.get("action").and_then(Value::as_str) {
            let fx = hook_action(&mut h, action, list(step, "args"));
            h.run(fx);
        }
        let known: Vec<&str> = KNOWN
            .iter()
            .filter(|(s, n, _, _)| *s == name && *n == i)
            .map(|(_, _, k, _)| *k)
            .collect();
        known_seen += known.len();
        h.check(step, &mut expected, &mut storage, &known, failures);
        if !known.is_empty() {
            let want = expected.clone();
            h.state = rebase(&h.state, &want, &known);
        }
    }
    for k in h.predates.iter().filter(|k| !h.predated.contains(*k)) {
        failures.push(format!(
            "{name}: {k} is listed in PREDATES, but matches (unlist it)"
        ));
    }
    (steps.len(), known_seen)
}

#[test]
fn replays_the_spec_streams() {
    let fx = fixture();
    let scenarios = fx["scenarios"].as_array().unwrap();
    // Every scenario's tab id is the same (`getRandomValues` is counted
    // from 0 per page).
    let tab = scenarios
        .iter()
        .find_map(|sc| sc["prelude"]["eventSource"].as_str())
        .unwrap()
        .split("tabId=")
        .nth(1)
        .unwrap()
        .to_owned();
    let mut failures = Vec::new();
    let (mut steps, mut known) = (0, 0);
    for sc in scenarios {
        let (n, k) = replay(&fx, sc, &tab, &mut failures);
        steps += n;
        known += k;
    }
    assert_eq!(known, KNOWN.len(), "a KNOWN entry names no step");
    assert!(
        failures.is_empty(),
        "{} of {steps} steps differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The task this fixture is held back for, when `sdk_snapshot.rs` lists it
/// in `PENDING_TS_RERECORD` (that list's tests check the task is open, and
/// `rerecord-goldens.mjs` fails once the fixture re-records with no drift).
fn held() -> Option<String> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../claudius-agent/tests/sdk_snapshot.rs");
    let src = std::fs::read_to_string(path).ok()?;
    let list = src
        .split_once("const PENDING_TS_RERECORD: &[(&str, &str)] = &[")?
        .1;
    let list = list.split_once("];")?.0;
    let entry = list.split_once(&format!("(\"{FIXTURE}\","))?.1;
    Some(entry.split('"').nth(1)?.to_owned())
}

/// The specs that mock the chat's stream, as the recorder picks them: a
/// `tests/e2e/*.spec.ts` that mentions `mockChatBackend` (from
/// `./helpers/mock-chat` or its own copy) or routes a `text/event-stream`.
fn canned_specs() -> BTreeSet<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/e2e");
    let mut out = BTreeSet::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if !name.ends_with(".spec.ts") {
            continue;
        }
        let src = std::fs::read_to_string(dir.join(&name)).unwrap();
        if src.contains("mockChatBackend") || src.contains("text/event-stream") {
            out.insert(format!("tests/e2e/{name}"));
        }
    }
    out
}

/// Every canned-stream spec on disk is in the fixture, each test with its
/// scenario or the reason it can't be captured, and every scenario is some
/// test's.
#[test]
fn the_fixture_accounts_for_every_canned_stream_spec() {
    let fx = fixture();
    let specs = fx["specs"].as_array().unwrap();
    let recorded: BTreeSet<String> = specs
        .iter()
        .map(|s| s["file"].as_str().unwrap().to_owned())
        .collect();
    let on_disk = canned_specs();
    let missing: Vec<_> = on_disk.difference(&recorded).collect();
    let gone: Vec<_> = recorded.difference(&on_disk).collect();
    if let Some(task) = held() {
        // Behind the TS on purpose: the specs a merge of main brought in wait
        // for the task that ports their `useSession` changes and re-records.
        eprintln!(
            "{FIXTURE} is held for {task}: {} specs not recorded, {} no longer canned",
            missing.len(),
            gone.len()
        );
    } else {
        assert!(
            missing.is_empty() && gone.is_empty(),
            "the fixture is behind tests/e2e (not recorded: {missing:?}; no longer canned: {gone:?}): {RECORD}"
        );
    }
    assert_eq!(recorded.len(), specs.len(), "a spec is listed twice");

    let all = fx["scenarios"].as_array().unwrap();
    let scenarios = all.len();
    let mut used = vec![false; scenarios];
    let (mut specs_captured, mut tests, mut captured) = (0, 0, 0);
    let (mut later_loads, mut customization) = (0, 0);
    for s in specs {
        let file = s["file"].as_str().unwrap();
        let list = s["tests"].as_array().unwrap();
        if let Some(reason) = s.get("reason") {
            // A spec that doesn't load in node has no tests to list.
            assert!(list.is_empty(), "{file}");
            assert!(!reason.as_str().unwrap().is_empty(), "{file}");
            continue;
        }
        assert!(!list.is_empty(), "{file}: no test");
        let mut any = false;
        for t in list {
            tests += 1;
            let title = t["title"].as_str().unwrap();
            match (t.get("scenario"), t.get("reason")) {
                (Some(i), None) => {
                    // The first load, then the later ones (U21e3): each a
                    // scenario, only a later one mounted at its own `start`.
                    let later = t.get("later").map_or(&[][..], |l| l.as_array().unwrap());
                    assert!(
                        t.get("later").is_none() || !later.is_empty(),
                        "{file} > {title}: `later` empty"
                    );
                    let mut loads = Vec::new();
                    for (n, i) in std::iter::once(i).chain(later).enumerate() {
                        let i = i.as_u64().unwrap() as usize;
                        assert!(i < scenarios, "{file} > {title}: scenario {i}");
                        assert_eq!(
                            all[i].get("start").is_some(),
                            n > 0,
                            "{file} > {title}: load {} `start`",
                            n + 1
                        );
                        customization += usize::from(all[i].get("page").is_some());
                        used[i] = true;
                        loads.push(i);
                    }
                    // A hook action that sends the tab elsewhere (U21e4)
                    // ends its page: the test's next load is that URL.
                    for (n, pair) in loads.windows(2).enumerate() {
                        let last = all[pair[0]]["steps"].as_array().and_then(|s| s.last());
                        if let Some(to) = last.and_then(assigned) {
                            assert_eq!(
                                all[pair[1]]["url"].as_str(),
                                Some(to),
                                "{file} > {title}: load {} after load {}'s assign",
                                n + 2,
                                n + 1
                            );
                        }
                    }
                    later_loads += later.len();
                    if let Some(stop) = t.get("stop") {
                        assert!(
                            !stop.as_str().unwrap().is_empty(),
                            "{file} > {title}: `stop`"
                        );
                    }
                    any = true;
                    captured += 1;
                }
                (None, Some(r)) => {
                    assert!(!r.as_str().unwrap().is_empty(), "{file} > {title}");
                    assert!(
                        t.get("later").is_none() && t.get("stop").is_none(),
                        "{file} > {title}"
                    );
                }
                _ => panic!("{file} > {title}: a scenario or a reason, not both or neither"),
            }
        }
        specs_captured += usize::from(any);
    }
    assert!(used.iter().all(|u| *u), "a scenario no test uses");
    // A hook action's steps (U21e4); one that assigns is its page's last.
    let mut actions = 0;
    for sc in all {
        let steps = sc["steps"].as_array().map_or(&[][..], Vec::as_slice);
        actions += steps.iter().filter(|s| s.get("action").is_some()).count();
        if let Some(k) = steps.iter().position(|s| assigned(s).is_some()) {
            assert_eq!(k + 1, steps.len(), "{}: steps after an assign", sc["name"]);
        }
    }
    // The recording on HEAD: 118 of the 120 specs and 253 of their 259
    // tests (3 of them customization chats, U21e2), 6 loads after a test's
    // first (U21e3, U21e4) and 1 hook action between loads (U21e4). A
    // re-record that captures fewer lost something.
    assert!(specs_captured >= 118, "{specs_captured} specs captured");
    assert!(captured >= 253, "{captured} of {tests} tests captured");
    assert!(
        customization >= 3,
        "{customization} customization chats captured"
    );
    assert!(later_loads >= 6, "{later_loads} later loads captured");
    assert!(
        actions >= 1,
        "{actions} hook actions between loads captured"
    );
}

/// [`UNRECORDED`] names keys the recording doesn't have: no scenario's
/// prelude (the whole snapshot) holds one.
#[test]
fn the_unrecorded_keys_are_not_in_the_fixture() {
    for sc in fixture()["scenarios"].as_array().unwrap() {
        let Some(state) = sc["prelude"].get("state").and_then(Value::as_object) else {
            continue;
        };
        for k in UNRECORDED {
            assert!(
                !state.contains_key(*k),
                "{FIXTURE}: {} records {k}: unlist it from UNRECORDED",
                sc["name"]
            );
        }
    }
}

/// Every [`PREDATES`] entry names a scenario of the fixture.
#[test]
fn every_predates_entry_names_a_scenario() {
    let fx = fixture();
    let names: Vec<&Value> = fx["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| &s["name"])
        .collect();
    for (scenario, what, _) in PREDATES {
        assert!(names.contains(&&json!(scenario)), "{scenario} ({what})");
    }
}
