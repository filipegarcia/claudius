//! A live chat (U04b): one `claudius-client` [`ChatState`] and its
//! [`Driver`] on the engine's runtime, as one `useSession` mount is in the
//! React app (`ChatSurface.tsx` mounts the hook once per page and switches
//! it between the strip's sessions with `switchSession`).
//!
//! [`LiveChat::spawn`] mounts the machine with the page's URL and runs it on
//! a tokio task: the driver's fetches, timers and event streams go over the
//! workspace's transport, the caller's actions arrive in order
//! ([`LiveChat::act`]), and each change is published as a [`ChatSnapshot`].
//! Dropping the last handle unmounts it (the hook's cleanup: the stream
//! closes, the timers stop).
//!
//! **Reading it (a transcript view, U05a's `TranscriptSource`).**
//! [`LiveChat::state`] is the latest state (an `Arc`, cheap to hold while
//! drawing), [`LiveChat::session_id`] the session it is bound to, and
//! [`LiveChat::changes`] a watch receiver that wakes on every new snapshot
//! (any executor; `changed()` errs once the chat is gone). Snapshots are
//! taken at most every [`PUBLISH_EVERY`], so a burst of stream deltas
//! costs one snapshot per frame. A snapshot is a `ChatState::clone`, which
//! shares the transcript (U04d: the messages, the subagent trails and the
//! seen sets are `Arc`s the machine copies on write), so it costs a list of
//! pointers rather than a deep copy (at 10k messages a stream delta's
//! snapshot, plus dropping the one before, takes ~0.1 ms instead of
//! ~6 ms), and two snapshots share every message no event wrote between
//! them. A transcript source is then `chat.session_id() == Some(id)` →
//! `chat.state()`, woken by `changes()`.
//!
//! The UI's effects (`history.replaceState`, a page load, `window`
//! events, console output) come out of [`LiveChat::spawn`]'s receiver, in
//! order.
//!
//! **Resting on a restored tab (U23).** [`LiveChat::spawn_resting`] mounts
//! a chat that doesn't boot yet: the strip's restored tab may be a session
//! another process is running (the desktop app), and the boot's
//! `POST /api/sessions { resume }` would start a second CLI on it. Until
//! the user acts in the tab, the chat only reads the session's transcript
//! off disk (`GET /api/sessions/transcript/<id>`, the history view's read)
//! into a picture of the session ([`Resting::transcript`], never driven),
//! and the machine stays unmounted: no boot, no stream, nothing bound. A
//! tab click while resting rests on that tab instead
//! ([`LiveChat::rest_on`]). The first [`LiveChat::act`] (a send, any of
//! the composer's or the pickers' calls) wakes it: the machine mounts at
//! the page's URL with `?session=<the tab>` (the boot then resumes that
//! session, one CLI), and that act and any after it run once the boot has
//! bound a session (or failed), as the TS's actions wait for
//! `sessionIdRef`. "+" on a resting chat mounts at `?new=1` instead
//! ([`LiveChat::start_fresh`]): a fresh session, no resume. The page's own
//! calls that aren't the user's ([`LiveChat::observe`]: visibility) don't
//! wake it; they reach the machine right after its mount.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use claudius_client::effect::Effect;
use claudius_client::event::ServerEvent;
use claudius_client::lifecycle::Mount;
use claudius_client::state::ChatState;
use claudius_client::{ClientEnv, SystemEnv};
use claudius_transport::driver::Driver;
use claudius_transport::{Request, Transport};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use crate::data::ActiveSessionState;
use crate::tab_store::{TabPage, TabStore};

/// How often, at most, a busy chat publishes a snapshot.
pub const PUBLISH_EVERY: Duration = Duration::from_millis(16);

/// The machine's clock and uuids are the system's; `sessionStorage` is
/// the window's (U04f: a browser tab's outlives the page's navigations),
/// in memory: it lives as long as the window.
#[derive(Debug, Default)]
pub struct AppEnv {
    pub storage: TabStore,
}

impl ClientEnv for AppEnv {
    fn now_ms(&mut self) -> f64 {
        SystemEnv.now_ms()
    }

    fn random_uuid(&mut self) -> String {
        SystemEnv.random_uuid()
    }

    fn session_storage(&mut self) -> Option<&mut dyn claudius_client::boot_guard::TabStorage> {
        Some(&mut self.storage)
    }
}

/// A chat [`crate::data::ShellData::open_chat`] mounted, and its UI
/// effects.
pub struct ChatPage {
    pub chat: LiveChat,
    pub ui: UnboundedReceiver<Effect>,
}

/// What the chat looked like after the actions up to `applied`. Its
/// messages are shared with the running machine and the other snapshots
/// (see the module docs).
#[derive(Clone, Debug)]
pub struct ChatSnapshot {
    pub state: Arc<ChatState>,
    /// The last [`LiveChat::act`] the state includes (0: none yet).
    pub applied: u64,
    /// Set while the chat rests on a restored tab (U23, see the module
    /// docs): `state` is then the unmounted machine's.
    pub resting: Option<Resting>,
    /// The resting picture kept visible between waking a resting tab and
    /// the live machine binding and finishing its initial replay (U23d).
    pub waking_picture: Option<Resting>,
}

/// What a resting chat shows (U23): the tab's session, and its transcript
/// read off disk once that answered.
#[derive(Clone, Debug)]
pub struct Resting {
    pub session: String,
    /// The session as its replay would draw it: `session_id` bound,
    /// `ready`, idle. A picture: nothing drives it.
    pub transcript: Option<Arc<ChatState>>,
}

type ActFn = Box<dyn FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send>;

/// A call into the chat's task.
enum Call {
    /// The user's: wakes a resting chat.
    Act(ActFn),
    /// The page's own: run now, or right after a resting chat's mount.
    Observe(ActFn),
    /// The strip moved to a tab the server doesn't hold (U23, U23c): rest on
    /// it, unmounting the machine first if awake.
    RestOn(String),
    /// The strip moved to a tab the server holds (U23c): attach directly,
    /// waking at `?session=<id>` if resting or calling `switch_session` if
    /// awake.
    SwitchTo(String),
    /// "+": a fresh session (a resting chat boots one instead of resuming).
    Fresh,
}

struct Inner {
    workspace_id: String,
    tx: mpsc::UnboundedSender<(u64, Call)>,
    snapshots: watch::Receiver<ChatSnapshot>,
    next: AtomicU64,
    /// The page's own requests ([`LiveChat::fetch`]): its transport, on
    /// its runtime.
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

/// A handle on a running chat. Clones share it; the chat unmounts when the
/// last one drops.
#[derive(Clone)]
pub struct LiveChat {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for LiveChat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveChat")
            .field("workspace_id", &self.inner.workspace_id)
            .field("session_id", &self.session_id())
            .finish_non_exhaustive()
    }
}

/// How the session strip and a live chat follow each other. The strip
/// binding a tab switches the chat (`switchSession`); the chat binding a
/// session by itself (its boot, "+", a `?session=` page) binds it in the
/// strip. `synced` is the session the two last agreed on; `switched` is
/// the strip's last switch (its [`LiveChat::act`] number, 0 for none): a
/// snapshot taken before it still shows the old session, and must not
/// move the strip back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatSync {
    synced: Option<String>,
    switched: u64,
}

impl ChatSync {
    /// Agreeing on `bound` (a chat mounted on the strip's bound tab boots
    /// that session anyway).
    pub fn new(bound: Option<String>) -> Self {
        ChatSync {
            synced: bound,
            switched: 0,
        }
    }

    /// The strip binds `bound`: the session to switch the chat to, unless
    /// they agree already. The switch's [`LiveChat::act`] number goes to
    /// [`ChatSync::switching`].
    pub fn on_strip(&mut self, bound: Option<&str>) -> Option<String> {
        let id = bound.filter(|b| self.synced.as_deref() != Some(*b))?;
        self.synced = Some(id.to_owned());
        Some(id.to_owned())
    }

    /// The strip's switch went out as act `seq`.
    pub fn switching(&mut self, seq: u64) {
        self.switched = seq;
    }

    /// A new snapshot: the session the chat moved to by itself, for the
    /// strip to bind. `None` while the strip's switch is in flight, or
    /// when the chat is where they agreed.
    pub fn on_snapshot(&mut self, snap: &ChatSnapshot) -> Option<String> {
        if snap.applied < self.switched {
            return None;
        }
        let id = snap.state.session_id.clone().filter(|s| !s.is_empty())?;
        if self.synced.as_deref() == Some(id.as_str()) {
            return None;
        }
        self.synced = Some(id.clone());
        Some(id)
    }
}

/// The bound tab's state (`activeTabStatus`'s input) from the chat: the
/// chat's own once it is on the session the strip bound; until then (a
/// switch in flight) a session starting, not the one it is leaving.
pub fn bound_tab_state(chat: &ChatState, bound: Option<&str>) -> ActiveSessionState {
    if chat.session_id.as_deref() != bound {
        return ActiveSessionState::default();
    }
    tab_state(chat)
}

/// A session's state as its tab's dot reads it (`activeTabStatus`'s
/// input: `ready`, `pending`, `errors.length > 0`, `needsInput`).
pub fn tab_state(chat: &ChatState) -> ActiveSessionState {
    ActiveSessionState {
        ready: chat.ready,
        pending: chat.pending,
        has_error: !chat.errors.is_empty(),
        needs_input: chat.needs_input,
    }
}

/// `newTabId()`: `tab-` and 16 hex digits.
/// The chat's merged session list (`useSession().sessions`: the live rows
/// over the last 25 on disk) as the strip reads it (U04e). `ChatSurface`
/// reads a tab's dot and label from that list, not from `/api/sessions`;
/// a row without an id is skipped.
pub fn session_rows(sessions: &[serde_json::Value]) -> Vec<crate::data::SessionSummary> {
    sessions
        .iter()
        .filter_map(|v| serde_json::from_value(v.clone()).ok())
        .collect()
}

pub fn new_tab_id() -> String {
    let id = uuid::Uuid::new_v4();
    let hex: String = id.as_bytes()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("tab-{hex}")
}

impl LiveChat {
    /// Mounts a chat at `href` (`http://localhost/<workspace id>`, with the
    /// page's `?session=` / `?new=1` / `?prompt=` if any) on `rt`, its
    /// requests over `transport`. `pathname` is the route's (`usePathname`).
    /// The chat is alone in its window ([`TabPage::new`]); see
    /// [`Self::spawn_on`].
    pub fn spawn(
        rt: &tokio::runtime::Handle,
        transport: Arc<dyn Transport>,
        workspace_id: &str,
        href: &str,
        pathname: &str,
    ) -> (LiveChat, UnboundedReceiver<Effect>) {
        Self::spawn_on(rt, transport, workspace_id, href, pathname, TabPage::new())
    }

    /// [`Self::spawn`] on a window's page (U04f): the chat's
    /// `sessionStorage` is `page.storage`, and its page load (the boot
    /// guard's) `page.load`.
    pub fn spawn_on(
        rt: &tokio::runtime::Handle,
        transport: Arc<dyn Transport>,
        workspace_id: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
    ) -> (LiveChat, UnboundedReceiver<Effect>) {
        Self::start(rt, transport, workspace_id, href, pathname, page, None)
    }

    /// [`Self::spawn_on`], resting on `session` until the user acts (U23,
    /// see the module docs): nothing boots, and `session`'s transcript is
    /// read off disk.
    pub fn spawn_resting(
        rt: &tokio::runtime::Handle,
        transport: Arc<dyn Transport>,
        workspace_id: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
        session: &str,
    ) -> (LiveChat, UnboundedReceiver<Effect>) {
        let rest = Some(session.to_owned());
        Self::start(rt, transport, workspace_id, href, pathname, page, rest)
    }

    fn start(
        rt: &tokio::runtime::Handle,
        transport: Arc<dyn Transport>,
        workspace_id: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
        rest: Option<String>,
    ) -> (LiveChat, UnboundedReceiver<Effect>) {
        let mut state = ChatState::new(new_tab_id());
        state.pathname = Some(pathname.to_owned());
        let (snap_tx, snapshots) = watch::channel(ChatSnapshot {
            state: Arc::new(state.clone()),
            applied: 0,
            resting: rest.clone().map(|session| Resting {
                session,
                transcript: None,
            }),
            waking_picture: None,
        });
        let (tx, rx) = mpsc::unbounded_channel();
        let (ui_tx, ui_rx) = unbounded();
        let href = href.to_owned();
        rt.spawn(host(
            state,
            transport.clone(),
            href,
            page,
            rest,
            rx,
            snap_tx,
            ui_tx,
        ));
        let chat = LiveChat {
            inner: Arc::new(Inner {
                workspace_id: workspace_id.to_owned(),
                tx,
                snapshots,
                next: AtomicU64::new(1),
                transport,
                rt: rt.clone(),
            }),
        };
        (chat, ui_rx)
    }

    pub fn workspace_id(&self) -> &str {
        &self.inner.workspace_id
    }

    /// The latest published state.
    pub fn state(&self) -> Arc<ChatState> {
        self.inner.snapshots.borrow().state.clone()
    }

    /// The latest snapshot, with the last action it includes.
    pub fn snapshot(&self) -> ChatSnapshot {
        self.inner.snapshots.borrow().clone()
    }

    /// The session the chat is bound to (`sessionId`).
    pub fn session_id(&self) -> Option<String> {
        self.inner.snapshots.borrow().state.session_id.clone()
    }

    /// The same mounted chat (a clone of it), not just the same session.
    pub fn ptr_eq(&self, other: &LiveChat) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// A receiver that wakes on each new snapshot.
    pub fn changes(&self) -> watch::Receiver<ChatSnapshot> {
        self.inner.snapshots.clone()
    }

    /// A request of the page's own (the status line's model list, the
    /// settings, the context poll), over the chat's transport on its
    /// runtime: `fetch(url)` as the page's other hooks make it. The
    /// receiver may be polled from any executor.
    pub fn fetch(
        &self,
        req: claudius_client::effect::FetchRequest,
    ) -> futures::channel::oneshot::Receiver<claudius_client::effect::FetchOutcome> {
        let (tx, rx) = futures::channel::oneshot::channel();
        self.fetch_then(req, move |outcome| {
            let _ = tx.send(outcome);
        });
        rx
    }

    /// [`Self::fetch`], handing the outcome to `f` on the chat's runtime.
    pub fn fetch_then(
        &self,
        req: claudius_client::effect::FetchRequest,
        f: impl FnOnce(claudius_client::effect::FetchOutcome) + Send + 'static,
    ) {
        let transport = self.inner.transport.clone();
        self.inner
            .rt
            .spawn(async move { f(transport.fetch_outcome(&req).await) });
    }

    /// A page load's GET (`window.open(url)`, U07i: `/export`'s download)
    /// over the chat's transport on its runtime: the response as the
    /// browser gets it, headers and bytes. The receiver may be polled from
    /// any executor.
    pub fn get(
        &self,
        url: &str,
    ) -> futures::channel::oneshot::Receiver<
        Result<claudius_transport::Response, claudius_transport::TransportError>,
    > {
        let (tx, rx) = futures::channel::oneshot::channel();
        let transport = self.inner.transport.clone();
        let req = claudius_transport::Request::get(url);
        self.inner.rt.spawn(async move {
            let _ = tx.send(transport.fetch(req).await);
        });
        rx
    }

    /// The chat's transport and runtime, for the page's requests a
    /// `FetchRequest` can't carry: U07c3's binary voice chunks and the
    /// voice stream's `EventSource` (`composer_host::LiveVoice`).
    pub fn transport(&self) -> (Arc<dyn Transport>, tokio::runtime::Handle) {
        (self.inner.transport.clone(), self.inner.rt.clone())
    }

    /// Runs `f` on the machine (an action, `switch_session`, ...) after
    /// every earlier call, and the effects it asks for; its sequence number
    /// (see [`ChatSnapshot::applied`]). A resting chat wakes for it, and
    /// runs it once its boot has bound a session (U23).
    pub fn act(
        &self,
        f: impl FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send + 'static,
    ) -> u64 {
        self.call(Call::Act(Box::new(f)))
    }

    /// [`Self::act`] for the page's own calls (`visibilitychange`): a
    /// resting chat keeps them for its mount and doesn't wake.
    pub fn observe(
        &self,
        f: impl FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send + 'static,
    ) -> u64 {
        self.call(Call::Observe(Box::new(f)))
    }

    /// The strip bound `session`, which the server doesn't hold (U23, U23c):
    /// rest on it and read its transcript off disk. If the chat is awake, it
    /// unmounts cleanly first.
    pub fn rest_on(&self, session: &str) -> u64 {
        self.call(Call::RestOn(session.to_owned()))
    }

    /// The strip bound `session`, which the server holds live (U23c): attach
    /// immediately — waking directly onto `session` if resting, or running
    /// `switch_session` if awake.
    pub fn switch_to(&self, session: &str) -> u64 {
        self.call(Call::SwitchTo(session.to_owned()))
    }

    /// "+": `createNewSession()`; a resting chat boots a fresh session
    /// (`?new=1`) instead, without resuming the one it rests on.
    pub fn start_fresh(&self) -> u64 {
        self.call(Call::Fresh)
    }

    /// "Start New Chat With …" and Quick Actions (U18c2):
    /// `createNewSessionWithDraft(draft)`.
    pub fn start_fresh_with_draft(&self, draft: &str) -> u64 {
        let draft = draft.to_owned();
        self.act(move |s, env| s.create_new_session_with_draft(&draft, env))
    }

    /// While the chat rests on a restored tab (U23): the tab's session and
    /// its transcript.
    pub fn resting(&self) -> Option<Resting> {
        self.inner.snapshots.borrow().resting.clone()
    }

    pub fn is_resting(&self) -> bool {
        self.inner.snapshots.borrow().resting.is_some()
    }

    fn call(&self, call: Call) -> u64 {
        let seq = self.inner.next.fetch_add(1, Ordering::SeqCst);
        let _ = self.inner.tx.send((seq, call));
        seq
    }
}

/// `encodeURIComponent`.
fn encode_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The URL a resting chat mounts at when it wakes: the page's, its query
/// replaced by `query` (`session=<id>` to resume the tab, `new=1` for a
/// fresh session).
pub fn wake_href(href: &str, query: &str) -> String {
    let end = href.find(['?', '#']).unwrap_or(href.len());
    format!("{}?{query}", &href[..end])
}

/// A resting chat's picture of `session` (U23): the transcript route's
/// messages through the reducer as the stream's replay delivers them
/// (`{ type: "sdk", message, at }`, `at` the message's time or one past
/// the last), then `replay_done` and `ready`. Its effects are dropped:
/// nothing drives it.
pub fn rest_picture(session: &str, tab_id: &str, messages: &[Value]) -> ChatState {
    let mut state = ChatState::new(tab_id);
    state.session_id = Some(session.to_owned());
    let mut env = AppEnv::default();
    let mut carried: Option<i64> = None;
    for m in messages {
        let parsed = m
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(claudius_core::js_date::date_parse);
        let at = match parsed {
            Some(p) => Some(p),
            None => carried.map(|c| c + 1),
        };
        carried = at.or(carried);
        let mut ev = json!({"type": "sdk", "message": m});
        if let Some(a) = at {
            ev["at"] = json!(a);
        }
        claudius_client::apply::apply(&mut state, ServerEvent::from_value(ev), &mut env);
    }
    for ev in [
        json!({"type": "replay_done", "hasMoreAbove": false}),
        json!({"type": "ready", "sessionId": session}),
    ] {
        claudius_client::apply::apply(&mut state, ServerEvent::from_value(ev), &mut env);
    }
    state
}

/// The transcript route's `messages` (`[]` for a reply that isn't one).
async fn read_transcript(transport: &Arc<dyn Transport>, session: &str) -> Vec<Value> {
    let url = format!("/api/sessions/transcript/{}", encode_component(session));
    let Ok(res) = transport.fetch(Request::get(url)).await else {
        return Vec::new();
    };
    if !res.ok() {
        return Vec::new();
    }
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(mut o)) => match o.remove("messages") {
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Reads `session`'s picture on the runtime, for the chat's task.
fn load_picture(
    transport: &Arc<dyn Transport>,
    session: String,
    tab_id: String,
    tx: &mpsc::UnboundedSender<(String, Arc<ChatState>)>,
) {
    let (transport, tx) = (transport.clone(), tx.clone());
    tokio::spawn(async move {
        let messages = read_transcript(&transport, &session).await;
        let picture = rest_picture(&session, &tab_id, &messages);
        let _ = tx.send((session, Arc::new(picture)));
    });
}

/// A resting chat's boot is over: a session is bound, or its create
/// failed. The acts that woke it can run.
fn boot_settled(state: &ChatState) -> bool {
    state.session_id.as_deref().is_some_and(|s| !s.is_empty()) || state.create_error.is_some()
}

/// Whether the live machine has taken over from the waking tab's resting
/// picture (U23d): boot failed, bound to a different session (e.g. skipped
/// by the crash-loop guard), or bound to `session` and finished its initial
/// replay.
pub(crate) fn wake_picture_done(state: &ChatState, session: &str) -> bool {
    if state.create_error.is_some() {
        return true;
    }
    match state.session_id.as_deref() {
        Some(id) if !id.is_empty() && id != session => true,
        Some(id) if id == session => !state.replaying,
        _ => false,
    }
}

/// The chat's task: mount (or rest, U23), then act on calls and run the
/// driver until the handles are gone, then unmount.
#[allow(clippy::too_many_arguments)]
async fn host(
    state: ChatState,
    transport: Arc<dyn Transport>,
    href: String,
    page: TabPage,
    rest: Option<String>,
    mut rx: mpsc::UnboundedReceiver<(u64, Call)>,
    snap_tx: watch::Sender<ChatSnapshot>,
    ui_tx: UnboundedSender<Effect>,
) {
    let tab_id = state.my_tab_id.clone();
    let pathname = state.pathname.clone();
    let storage = page.storage;
    let make_driver = |state: ChatState| {
        let env = AppEnv {
            storage: storage.clone(),
        };
        let ui_tx = ui_tx.clone();
        Driver::new(state, env, transport.clone(), move |e| {
            let _ = ui_tx.unbounded_send(e);
        })
    };
    let fresh_state = || {
        let mut s = ChatState::new(tab_id.clone());
        s.pathname = pathname.clone();
        s
    };
    let mut driver = make_driver(state);
    let page_load = page.load;
    let mount = move |driver: &mut Driver<AppEnv>, href: &str| {
        driver.act(|s, env| s.mount(Mount { href, page_load }, env));
    };
    let (pic_tx, mut pic_rx) = mpsc::unbounded_channel();
    let mut resting = match rest {
        Some(session) => {
            load_picture(&transport, session.clone(), tab_id.clone(), &pic_tx);
            Some(Resting {
                session,
                transcript: None,
            })
        }
        None => {
            mount(&mut driver, &href);
            None
        }
    };
    // The resting picture kept visible while waking until the live replay
    // binds (U23d).
    let mut waking_picture: Option<Resting> = None;
    // The page's own calls while resting, for the mount.
    let mut observed: Vec<ActFn> = Vec::new();
    // The acts that woke the chat (and any after), until its boot binds.
    let mut held: VecDeque<(u64, ActFn)> = VecDeque::new();
    let mut applied = 0;
    // A shallow copy: the messages stay shared until the machine writes one.
    let publish = |driver: &Driver<AppEnv>,
                   applied: u64,
                   resting: &Option<Resting>,
                   waking_picture: &Option<Resting>| {
        snap_tx.send_replace(ChatSnapshot {
            state: Arc::new(driver.state.clone()),
            applied,
            resting: resting.clone(),
            waking_picture: waking_picture.clone(),
        });
    };
    publish(&driver, applied, &resting, &waking_picture);
    let mut due: Option<tokio::time::Instant> = None;
    loop {
        let busy = resting.is_none() && driver.busy();
        tokio::select! {
            call = rx.recv() => match call {
                Some((seq, call)) => match call {
                    Call::Observe(f) if resting.is_some() => observed.push(f),
                    Call::Observe(f) => {
                        driver.act(f);
                        applied = seq;
                    }
                    Call::RestOn(session) => {
                        waking_picture = None;
                        if let Some(r) = resting.as_mut() {
                            if r.session != session {
                                load_picture(&transport, session.clone(), tab_id.clone(), &pic_tx);
                                *r = Resting {
                                    session,
                                    transcript: None,
                                };
                            }
                        } else {
                            // Cutting from awake to resting (U23c): unmount and
                            // drop the running driver (streams, timers, in-flight
                            // fetches), then rest on the cold tab's disk picture.
                            driver.act(|s, _| s.unmount());
                            driver = make_driver(fresh_state());
                            held.clear();
                            observed.clear();
                            load_picture(&transport, session.clone(), tab_id.clone(), &pic_tx);
                            resting = Some(Resting {
                                session,
                                transcript: None,
                            });
                        }
                        applied = seq;
                    }
                    Call::SwitchTo(session) => {
                        if let Some(r) = resting.take() {
                            waking_picture = (r.session == session).then_some(r);
                            let query = format!("session={}", encode_component(&session));
                            mount(&mut driver, &wake_href(&href, &query));
                            for f in observed.drain(..) {
                                driver.act(f);
                            }
                            applied = seq;
                        } else if !held.is_empty() {
                            waking_picture = None;
                            held.push_back((
                                seq,
                                Box::new(move |s, env| s.switch_session(&session, env)),
                            ));
                        } else {
                            waking_picture = None;
                            driver.act(move |s, env| s.switch_session(&session, env));
                            applied = seq;
                        }
                    }
                    Call::Fresh => {
                        waking_picture = None;
                        if resting.take().is_some() {
                            mount(&mut driver, &wake_href(&href, "new=1"));
                            for f in observed.drain(..) {
                                driver.act(f);
                            }
                        } else {
                            driver.act(|s, env| s.create_new_session(env));
                        }
                        applied = seq;
                    }
                    Call::Act(f) => {
                        if let Some(r) = resting.take() {
                            let query = format!("session={}", encode_component(&r.session));
                            waking_picture = Some(r);
                            mount(&mut driver, &wake_href(&href, &query));
                            for f in observed.drain(..) {
                                driver.act(f);
                            }
                            held.push_back((seq, f));
                        } else if !held.is_empty() {
                            held.push_back((seq, f));
                        } else {
                            driver.act(f);
                            applied = seq;
                        }
                    }
                },
                None => break,
            },
            _ = driver.step(), if busy => {}
            Some((session, picture)) = pic_rx.recv() => {
                if let Some(r) = resting.as_mut().filter(|r| r.session == session) {
                    r.transcript = Some(picture);
                } else if let Some(w) = waking_picture.as_mut().filter(|w| w.session == session) {
                    w.transcript = Some(picture);
                }
            }
            _ = tokio::time::sleep_until(due.unwrap_or_else(tokio::time::Instant::now)), if due.is_some() => {
                publish(&driver, applied, &resting, &waking_picture);
                due = None;
                continue;
            }
        }
        if !held.is_empty() && boot_settled(&driver.state) {
            for (seq, f) in held.drain(..) {
                driver.act(f);
                applied = seq;
            }
        }
        if let Some(w) = &waking_picture
            && wake_picture_done(&driver.state, &w.session)
        {
            waking_picture = None;
        }
        if due.is_none() {
            due = Some(tokio::time::Instant::now() + PUBLISH_EVERY);
        }
    }
    if resting.is_none() {
        driver.act(|s, _| s.unmount());
    }
    publish(&driver, applied, &resting, &waking_picture);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use claudius_client::state::ChatState;
    use serde_json::json;

    use super::{ChatSnapshot, ChatSync, LiveChat, bound_tab_state};
    use crate::data::ActiveSessionState;

    fn snap(session: Option<&str>, applied: u64) -> ChatSnapshot {
        let mut state = ChatState::new("tab-0");
        state.session_id = session.map(str::to_owned);
        ChatSnapshot {
            state: Arc::new(state),
            applied,
            resting: None,
            waking_picture: None,
        }
    }

    #[test]
    fn the_strip_and_the_chat_follow_each_other() {
        let mut sync = ChatSync::new(Some("a".into()));
        // The chat boots the bound tab: nothing to do either way.
        assert_eq!(sync.on_strip(Some("a")), None);
        assert_eq!(sync.on_snapshot(&snap(None, 0)), None);
        assert_eq!(sync.on_snapshot(&snap(Some(""), 0)), None);
        assert_eq!(sync.on_snapshot(&snap(Some("a"), 0)), None);
        // The chat makes a session ("+"): the strip binds it, once.
        assert_eq!(sync.on_snapshot(&snap(Some("b"), 0)), Some("b".into()));
        assert_eq!(sync.on_snapshot(&snap(Some("b"), 0)), None);
        assert_eq!(sync.on_strip(Some("b")), None);
        assert_eq!(sync.on_strip(None), None);
        // A tab click: the chat switches; snapshots from before the switch
        // (still on b) don't move the strip back.
        assert_eq!(sync.on_strip(Some("a")), Some("a".into()));
        sync.switching(5);
        assert_eq!(sync.on_snapshot(&snap(Some("b"), 4)), None);
        assert_eq!(sync.on_snapshot(&snap(Some("b"), 4)), None);
        // From the switch on, the chat leads again.
        assert_eq!(sync.on_snapshot(&snap(None, 5)), None);
        assert_eq!(sync.on_snapshot(&snap(Some("a"), 6)), None);
        assert_eq!(sync.on_snapshot(&snap(Some("c"), 6)), Some("c".into()));
        // A switch that didn't take (the session is gone): the chat's own
        // pick is bound.
        assert_eq!(sync.on_strip(Some("d")), Some("d".into()));
        sync.switching(7);
        assert_eq!(sync.on_snapshot(&snap(Some("c"), 7)), Some("c".into()));
    }

    #[test]
    fn the_bound_tab_reads_the_chat_once_it_is_there() {
        let mut st = ChatState::new("tab-0");
        st.session_id = Some("a".into());
        st.ready = true;
        st.pending = true;
        st.needs_input = true;
        st.errors.push(json!({"message": "boom"}));
        let live = ActiveSessionState {
            ready: true,
            pending: true,
            has_error: true,
            needs_input: true,
        };
        assert_eq!(bound_tab_state(&st, Some("a")), live);
        st.errors.clear();
        assert!(!bound_tab_state(&st, Some("a")).has_error);
        // Mid-switch: a session starting, not the one being left.
        for bound in [Some("b"), None] {
            assert_eq!(
                bound_tab_state(&st, bound),
                ActiveSessionState::default(),
                "{bound:?}"
            );
        }
    }

    #[test]
    fn a_live_chat_can_be_shared_with_a_view() {
        fn shareable<T: Send + Sync + Clone + 'static>() {}
        shareable::<LiveChat>();
    }

    #[test]
    fn tab_ids_are_new_tab_ids() {
        let a = super::new_tab_id();
        let b = super::new_tab_id();
        assert_ne!(a, b);
        for id in [a, b] {
            let hex = id.strip_prefix("tab-").expect("the prefix");
            assert_eq!(hex.len(), 16, "{id}");
            assert!(
                hex.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            );
        }
    }

    #[test]
    fn wake_picture_stays_until_the_live_replay_binds() {
        let mut st = ChatState::new("tab-0");
        // Unbound: keep the resting picture.
        assert!(!super::wake_picture_done(&st, "s1"));
        // Bound to s1, still replaying: keep the resting picture.
        st.session_id = Some("s1".into());
        st.replaying = true;
        assert!(!super::wake_picture_done(&st, "s1"));
        // Replay done on s1: live transcript takes over.
        st.replaying = false;
        assert!(super::wake_picture_done(&st, "s1"));
        // Bound to a different session (e.g. skipped boot): release immediately.
        st.session_id = Some("s2".into());
        st.replaying = true;
        assert!(super::wake_picture_done(&st, "s1"));
        // Create error before binding: release so the error shows.
        let mut err = ChatState::new("tab-1");
        err.create_error = Some("boom".into());
        assert!(super::wake_picture_done(&err, "s1"));
    }
}
