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
//!
//! A tab whose resume fails rests again, with the error on its picture
//! ([`Resting::error`], GF302): the next act, or a click on the tab, tries
//! once more.
//!
//! **Which chat is on screen (GF301).** The machine's own
//! [`LiveChat::state`] and [`LiveChat::session_id`] are the *awake* chat's:
//! empty at rest. What the page draws, and what the user means, is
//! [`LiveChat::shown_session`] / [`LiveChat::shown_state`]: the resting
//! tab's picture, the waking one's, then the machine's. Its
//! `ChatState::resting()` says which of the two it is.
//!
//! **Whose call it is (GF176 to GF179).** What is asked while a tab wakes
//! waits for that tab's session and runs on no other. When the user leaves
//! first ("+", another tab, another page, the tab closed) or the start
//! fails, each waiting call is answered as not sent, once
//! ([`LiveChat::act_on`]), as the TS's superseded `wake()` answers
//! `no session`; the composer then puts the message in that session's
//! draft. A `!` command isn't cancelled by leaving in the TS, so it still
//! runs, once the session is up. A call that did go out is answered by its
//! own reply, even after the page that made it is gone: the chat's task
//! stays until its last caller has its answer.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_client::effect::{Effect, FetchOutcome, FetchRequest};
use claudius_client::event::ServerEvent;
use claudius_client::lifecycle::{Mount, Woken};
use claudius_client::state::ChatState;
use claudius_client::{ClientEnv, SystemEnv};
use claudius_transport::driver::Driver;
use claudius_transport::{Lanes, Request, Transport};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use crate::data::ActiveSessionState;
use crate::pane::PaneId;
use crate::tab_store::{TabPage, TabStore};

/// How often, at most, a busy chat publishes a snapshot.
pub const PUBLISH_EVERY: Duration = Duration::from_millis(16);

/// How often a resting chat asks for the session list while one runs, as
/// the hook's 30 s poll does whether or not its tab is awake.
const REST_POLL: Duration = Duration::from_secs(30);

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
    /// The tab whose resume is out.
    pub waking: Option<String>,
    /// The session has been opening for [`SLOW_OPEN`] without an answer
    /// (GF1106).
    pub slow_open: Option<SlowOpen>,
}

/// How long a session may take to open before the page says so.
pub const SLOW_OPEN: std::time::Duration = std::time::Duration::from_secs(10);

/// A session that takes long to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlowOpen {
    /// It is an existing one: opening it again makes no second session.
    pub again: bool,
}

impl ChatSnapshot {
    /// The session on screen (the TS's `sessionId`, which names a resting
    /// tab too): the one it rests on, the one it wakes, else the bound one.
    pub fn shown_session(&self) -> Option<&str> {
        let picture = self.resting.as_ref().or(self.waking_picture.as_ref());
        self.resting
            .as_ref()
            .map(|r| r.session.as_str())
            .or(self.waking.as_deref())
            .or(picture.map(|r| r.session.as_str()))
            .or(self.state.session_id.as_deref())
            .filter(|s| !s.is_empty())
    }

    /// [`Self::shown_session`]'s state: its picture at rest and while it
    /// wakes, else the machine's. `None` until there is one.
    pub fn shown_state(&self) -> Option<Arc<ChatState>> {
        let id = self.shown_session()?;
        if let Some(r) = &self.resting {
            return r.transcript.clone();
        }
        self.waking_picture
            .as_ref()
            .filter(|w| w.session == id)
            .and_then(|w| w.transcript.clone())
            .or_else(|| (self.state.session_id.as_deref() == Some(id)).then(|| self.state.clone()))
    }

    /// Something was sent to the tab, which is still waking (GF912).
    pub fn sent_while_waking(&self) -> bool {
        self.waking_picture
            .as_ref()
            .is_some_and(|w| !w.shows.fns.is_empty())
    }

    /// A tab's resume is out, or its replay hasn't taken over yet.
    pub fn is_waking(&self) -> bool {
        self.waking.is_some() || self.waking_picture.is_some()
    }
}

/// What a resting chat shows (U23): the tab's session, and its transcript
/// read off disk once that answered.
#[derive(Clone, Debug)]
pub struct Resting {
    pub session: String,
    /// The session as its replay would draw it: `session_id` bound,
    /// `ready`, idle. A picture: nothing drives it.
    pub transcript: Option<Arc<ChatState>>,
    /// Why its last resume failed (GF302).
    pub error: Option<String>,
    shows: Shows,
}

impl Resting {
    fn on(session: String) -> Resting {
        Resting {
            session,
            transcript: None,
            error: None,
            shows: Shows::default(),
        }
    }

    /// The picture landed; a resume may have failed before it, or messages
    /// been sent.
    fn landed(&mut self, picture: Arc<ChatState>) {
        self.transcript = Some(picture);
        self.show_error();
        let shows = std::mem::take(&mut self.shows);
        for f in shows.fns {
            self.show(f);
        }
    }

    /// A message for the waking tab, on its picture at once.
    fn show(&mut self, f: ShowFn) {
        if let Some(p) = self.transcript.as_mut() {
            self.shows.base.get_or_insert_with(|| p.clone());
            let p = Arc::make_mut(p);
            // The picture is of a resting tab: nothing wakes it.
            let resting = p.resting_id.take();
            f(p);
            p.resting_id = resting;
        }
        self.shows.fns.push(f);
    }

    fn failed(&mut self, error: Option<String>) {
        // What was sent goes back to the box.
        if let Some(base) = std::mem::take(&mut self.shows).base {
            self.transcript = Some(base);
        }
        self.error = error;
        self.show_error();
    }

    /// The failed create's error where the machine puts it (`errors` and
    /// `create_error`).
    fn show_error(&mut self) {
        if let (Some(p), Some(e)) = (self.transcript.as_mut(), self.error.as_ref()) {
            let p = Arc::make_mut(p);
            p.errors.push(json!(e));
            p.create_error = Some(e.clone());
        }
    }

    /// Tried again: the last error goes.
    fn retried(mut self) -> Resting {
        if let Some(e) = self.error.take()
            && let Some(p) = self.transcript.as_mut()
        {
            let p = Arc::make_mut(p);
            p.errors.retain(|x| x.as_str() != Some(e.as_str()));
            p.create_error = None;
        }
        self
    }
}

/// What the page shows of a message until the tab it is for has woken.
type ShowFn = Arc<dyn Fn(&mut ChatState) + Send + Sync>;

/// The messages sent to a tab while it wakes, as its picture shows them
/// (GF912).
#[derive(Clone, Default)]
struct Shows {
    fns: Vec<ShowFn>,
    /// The picture without them, for a tab that doesn't wake.
    base: Option<Arc<ChatState>>,
}

impl std::fmt::Debug for Shows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} shown", self.fns.len())
    }
}

type ActFn = Box<dyn FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send>;

/// Where a call's result goes; dropped, its promise never settles with a
/// value (a rejected one). Counted while it lives ([`LiveChat::waiting`]).
struct Answer {
    tx: Option<oneshot::Sender<Value>>,
    waiting: Arc<AtomicUsize>,
}

impl Answer {
    fn new(waiting: &Arc<AtomicUsize>) -> (Answer, oneshot::Receiver<Value>) {
        let (tx, rx) = oneshot::channel();
        waiting.fetch_add(1, Ordering::SeqCst);
        let answer = Answer {
            tx: Some(tx),
            waiting: waiting.clone(),
        };
        (answer, rx)
    }

    fn send(mut self, v: Value) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(v);
        }
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        self.waiting.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the hook's `send` answers without its session.
fn no_session() -> Value {
    json!({"ok": false, "error": "no session"})
}

/// The message a goal starts Claude with (`startGoal`): sent on the goal's
/// own session once `setGoal` settled, or on none.
struct Opening {
    /// `sendIfGoalFails`.
    if_goal_fails: bool,
    send: ActFn,
    answer: Answer,
}

/// Who hears that a call without an answer (a pick of model, mode, ...) made
/// in `pane` wasn't sent (GF386).
#[derive(Clone)]
pub(crate) struct PickNotice {
    pub(crate) tx: UnboundedSender<PaneId>,
    pub(crate) pane: PaneId,
}

impl PickNotice {
    pub(crate) fn send(&self) {
        let _ = self.tx.unbounded_send(self.pane);
    }
}

/// A call made for one session.
struct SessionCall {
    session: String,
    act: ActFn,
    /// Who waits for its result, and the result when it wasn't sent.
    answer: Option<(Answer, Value)>,
    opening: Option<Opening>,
    /// What the page shows of it while it waits for the wake.
    show: Option<ShowFn>,
    /// Told when it isn't sent, for a call without an answer (GF386).
    unsent: Option<PickNotice>,
}

impl SessionCall {
    /// Settles it without running it.
    fn not_sent(self) {
        if let Some((answer, unsent)) = self.answer {
            answer.send(unsent);
        }
        if let Some(o) = self.opening {
            o.answer.send(no_session());
        }
        if let Some(n) = self.unsent {
            n.send();
        }
    }
}

/// A `!` command's request, for the session whose encoded id is in its URL.
struct Bash {
    req: FetchRequest,
    tx: oneshot::Sender<FetchOutcome>,
}

/// A title for one session.
struct Rename {
    session: String,
    title: String,
    answer: Answer,
}

/// A fresh session, by what asked for it.
enum Fresh {
    /// "+".
    Plain,
    /// `/clear` and the header's Clear, which wait for the new id.
    Answered(Answer),
    /// "Start New Chat With …".
    Draft(String),
    /// A worktree's Open.
    At(String),
}

/// A call that waits for the tab to wake.
enum Held {
    /// The page's, for the session that is waking.
    Act(ActFn),
    Session(SessionCall),
    Bash(Bash),
}

/// A tab that is waking (its boot's create is out), and what was asked of
/// it meanwhile, in order.
struct Waking {
    session: String,
    held: VecDeque<(u64, Held)>,
}

/// A call into the chat's task.
enum Call {
    /// The user's: wakes a resting chat.
    Act(ActFn),
    /// The user's, for one session: wakes a chat resting on it.
    Session(SessionCall),
    /// A `!` command: wakes a chat resting on its session.
    Bash(Bash),
    /// The page's own: run now, or right after a resting chat's mount.
    Observe(ActFn),
    /// The window was hidden or shown (`visibilitychange`).
    Visibility { hidden: bool },
    /// The user's, on what the page shows of one session (a banner's
    /// close): never wakes it.
    Shown { session: String, act: ActFn },
    /// The user's title: saved without waking a resting tab.
    Rename(Rename),
    /// The page's session list (`refreshSessions()`).
    Sessions,
    /// The strip moved to a tab the server doesn't hold (U23, U23c): rest on
    /// it, unmounting the machine first if awake.
    RestOn(String),
    /// The strip moved to a tab the server holds (U23c): attach directly,
    /// waking at `?session=<id>` if resting or calling `switch_session` if
    /// awake.
    SwitchTo(String),
    /// The session asked for doesn't open: ask again (GF1106).
    OpenAgain(String),
    /// A fresh session (a resting chat boots one instead of resuming).
    Fresh(Fresh),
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
    /// The window's write lanes ([`TabPage::lanes`]).
    lanes: Lanes,
    /// The calls that wait for their result.
    waiting: Arc<AtomicUsize>,
}

/// What a page's own requests need, without keeping its chat mounted: a
/// draft is saved after the page is gone.
#[derive(Clone)]
pub struct PageIo {
    pub transport: Arc<dyn Transport>,
    pub rt: tokio::runtime::Handle,
    pub lanes: Lanes,
}

impl PageIo {
    /// `fetch(req)`, a session's writes in their order. The receiver may be
    /// polled from any executor.
    pub fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        let (tx, rx) = oneshot::channel();
        self.fetch_to(req, tx);
        rx
    }

    fn fetch_to(&self, req: FetchRequest, tx: oneshot::Sender<FetchOutcome>) {
        let sent = self.lanes.fetch(self.transport.clone(), req);
        self.rt.spawn(async move {
            let _ = tx.send(sent.await);
        });
    }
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
    /// The strip's [`picks`](crate::tabs::TabStrip::picks) at the last look.
    picks: u64,
    /// The chat has shown a session since it mounted: with none now, it
    /// isn't booting but left that one.
    landed: bool,
    /// Where [`Self::on_pick`] sent it, until it is there.
    going: Option<String>,
}

impl ChatSync {
    /// Agreeing on `bound` (a chat mounted on the strip's bound tab boots
    /// that session anyway).
    pub fn new(bound: Option<String>) -> Self {
        ChatSync {
            synced: bound,
            switched: 0,
            picks: 0,
            landed: false,
            going: None,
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

    /// The user picked `active` on the strip again: the session to go back
    /// to when the chat has left it for one that hasn't started, or didn't
    /// (GF392). [`Self::on_strip`] alone sees no change there.
    pub fn on_pick(
        &mut self,
        picks: u64,
        active: Option<&str>,
        snap: &ChatSnapshot,
    ) -> Option<String> {
        if std::mem::replace(&mut self.picks, picks) == picks {
            return None;
        }
        let id = active.filter(|a| self.synced.as_deref() == Some(*a))?;
        if !self.left(snap) || (self.going.as_deref() == Some(id) && !failed(&snap.state)) {
            return None;
        }
        self.going = Some(id.to_owned());
        Some(id.to_owned())
    }

    /// The chat shows no session, and isn't booting its first one: a new
    /// chat hasn't started, or didn't.
    pub fn left(&self, snap: &ChatSnapshot) -> bool {
        snap.applied >= self.switched
            && snap.shown_session().is_none()
            && (self.landed || failed(&snap.state))
    }

    /// The strip's switch went out as act `seq`.
    pub fn switching(&mut self, seq: u64) {
        self.switched = seq;
    }

    /// A new snapshot: the session the chat moved to by itself, for the
    /// strip to bind. `None` while the strip's switch is in flight, or
    /// when the chat is where they agreed.
    pub fn on_snapshot(&mut self, snap: &ChatSnapshot) -> Option<String> {
        if snap.shown_session().is_some() && snap.applied >= self.switched {
            self.landed = true;
            self.going = None;
        }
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

/// A create failed and nothing has been tried since (`catchingUp`).
fn failed(state: &ChatState) -> bool {
    state.create_error.is_some() && !state.catching_up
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
        Self::spawn_resting_read(
            rt,
            transport,
            workspace_id,
            href,
            pathname,
            page,
            session,
            None,
        )
    }

    /// [`Self::spawn_resting`], `session`'s transcript on its way already.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_resting_read(
        rt: &tokio::runtime::Handle,
        transport: Arc<dyn Transport>,
        workspace_id: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
        session: &str,
        read: Option<EarlyRead>,
    ) -> (LiveChat, UnboundedReceiver<Effect>) {
        let rest = Some((session.to_owned(), read));
        Self::start(rt, transport, workspace_id, href, pathname, page, rest)
    }

    fn start(
        rt: &tokio::runtime::Handle,
        transport: Arc<dyn Transport>,
        workspace_id: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
        rest: Option<(String, Option<EarlyRead>)>,
    ) -> (LiveChat, UnboundedReceiver<Effect>) {
        let mut state = ChatState::new(new_tab_id());
        state.pathname = Some(pathname.to_owned());
        let (snap_tx, snapshots) = watch::channel(ChatSnapshot {
            state: Arc::new(state.clone()),
            applied: 0,
            resting: rest.as_ref().map(|(id, _)| Resting::on(id.clone())),
            waking_picture: None,
            waking: None,
            slow_open: None,
        });
        let (tx, rx) = mpsc::unbounded_channel();
        let (ui_tx, ui_rx) = unbounded();
        let href = href.to_owned();
        let io = PageIo {
            transport: transport.clone(),
            rt: rt.clone(),
            lanes: page.lanes.clone(),
        };
        let lanes = page.lanes.clone();
        rt.spawn(host(state, io, href, page, rest, rx, snap_tx, ui_tx));
        let chat = LiveChat {
            inner: Arc::new(Inner {
                workspace_id: workspace_id.to_owned(),
                tx,
                snapshots,
                next: AtomicU64::new(1),
                transport,
                rt: rt.clone(),
                lanes,
                waiting: Arc::default(),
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

    /// The session on screen ([`ChatSnapshot::shown_session`]).
    pub fn shown_session(&self) -> Option<String> {
        let snap = self.inner.snapshots.borrow();
        snap.shown_session().map(str::to_owned)
    }

    /// Its state ([`ChatSnapshot::shown_state`]).
    pub fn shown_state(&self) -> Option<Arc<ChatState>> {
        self.inner.snapshots.borrow().shown_state()
    }

    /// What the page's hosts read: [`Self::shown_state`], or the machine's
    /// own while there is none.
    pub fn page_state(&self) -> Arc<ChatState> {
        let snap = self.snapshot();
        snap.shown_state().unwrap_or(snap.state)
    }

    /// The session the machine is bound to: none at rest (see
    /// [`Self::shown_session`]).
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
        self.io().fetch(req)
    }

    /// The page's requests without the chat (see [`PageIo`]).
    pub fn io(&self) -> PageIo {
        PageIo {
            transport: self.inner.transport.clone(),
            rt: self.inner.rt.clone(),
            lanes: self.inner.lanes.clone(),
        }
    }

    /// [`Self::fetch`], handing the outcome to `f` on the chat's runtime.
    pub fn fetch_then(
        &self,
        req: claudius_client::effect::FetchRequest,
        f: impl FnOnce(claudius_client::effect::FetchOutcome) + Send + 'static,
    ) {
        let sent = self.inner.lanes.fetch(self.inner.transport.clone(), req);
        self.inner.rt.spawn(async move { f(sent.await) });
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
    /// runs it once its boot has bound the tab's session (U23); if the boot
    /// binds none, or another, it isn't run.
    pub fn act(
        &self,
        f: impl FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send + 'static,
    ) -> u64 {
        self.call(Call::Act(Box::new(f)))
    }

    /// Runs `f` on the machine for `session` and hands back its result (its
    /// `ActionResolved`): a chat resting on `session` wakes for it. With
    /// `session` not the chat's when `f`'s turn comes, `f` doesn't run and
    /// the result is `unsent`.
    pub fn act_on(
        &self,
        session: &str,
        f: impl FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send + 'static,
        unsent: Value,
    ) -> oneshot::Receiver<Value> {
        self.act_shown(session, f, unsent, None)
    }

    /// [`Self::act_on`]; `show` puts it on a waking tab's picture until `f`
    /// has run.
    pub(crate) fn act_shown(
        &self,
        session: &str,
        f: impl FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send + 'static,
        unsent: Value,
        show: Option<ShowFn>,
    ) -> oneshot::Receiver<Value> {
        let (answer, rx) = Answer::new(&self.inner.waiting);
        self.call(Call::Session(SessionCall {
            session: session.to_owned(),
            act: Box::new(f),
            answer: Some((answer, unsent)),
            opening: None,
            show,
            unsent: None,
        }));
        rx
    }

    /// [`Self::act_on`] for an action without a result.
    pub fn tell(
        &self,
        session: &str,
        f: impl FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send + 'static,
    ) -> u64 {
        self.tell_or(session, f, None)
    }

    /// [`Self::tell`]; `unsent` hears of it when `f` isn't run: the user left
    /// the tab before it woke, or it didn't.
    pub(crate) fn tell_or(
        &self,
        session: &str,
        f: impl FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send + 'static,
        unsent: Option<PickNotice>,
    ) -> u64 {
        self.call(Call::Session(SessionCall {
            session: session.to_owned(),
            act: Box::new(f),
            answer: None,
            opening: None,
            show: None,
            unsent,
        }))
    }

    /// Runs `f` on what the page shows of `session`, without waking it: on
    /// a resting or waking tab's picture (its effects are dropped), else as
    /// [`Self::tell`].
    pub fn on_shown(
        &self,
        session: &str,
        f: impl FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send + 'static,
    ) -> u64 {
        self.call(Call::Shown {
            session: session.to_owned(),
            act: Box::new(f),
        })
    }

    /// `renameTitle(title)` on `session`, its result as
    /// [`Self::act_on`]'s. A resting tab stays asleep: the route writes the
    /// title to the transcript.
    pub fn rename(&self, session: &str, title: &str) -> oneshot::Receiver<Value> {
        let (answer, rx) = Answer::new(&self.inner.waiting);
        self.call(Call::Rename(Rename {
            session: session.to_owned(),
            title: title.to_owned(),
            answer,
        }));
        rx
    }

    /// `refreshSessions()`; on a resting tab too, which stays asleep.
    pub fn refresh_sessions(&self) -> u64 {
        self.call(Call::Sessions)
    }

    /// `startGoal`'s two requests on `session`: `goal` (`setGoal`), then
    /// `send` (the message it starts Claude with), whether or not the page
    /// is still there by then, but never on another session
    /// (`expectSessionId`). The receivers get `goal`'s result and the
    /// send's; the send's is closed when a failed goal means it isn't sent.
    pub fn start_goal(
        &self,
        session: &str,
        goal: impl FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send + 'static,
        send: impl FnOnce(&mut ChatState, &mut AppEnv) -> Vec<Effect> + Send + 'static,
        if_goal_fails: bool,
    ) -> (oneshot::Receiver<Value>, oneshot::Receiver<Value>) {
        let (answer, goal_rx) = Answer::new(&self.inner.waiting);
        let (sent, send_rx) = Answer::new(&self.inner.waiting);
        self.call(Call::Session(SessionCall {
            session: session.to_owned(),
            act: Box::new(goal),
            answer: Some((answer, json!({"ok": false, "error": "no active session"}))),
            opening: Some(Opening {
                if_goal_fails,
                send: Box::new(send),
                answer: sent,
            }),
            show: None,
            unsent: None,
        }));
        (goal_rx, send_rx)
    }

    /// A `!` command's `POST /api/sessions/<id>/bash`: after what was asked
    /// before it, once its session is up.
    pub fn bash(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        let (tx, rx) = oneshot::channel();
        self.call(Call::Bash(Bash { req, tx }));
        rx
    }

    /// The calls whose result is still out.
    pub fn waiting(&self) -> usize {
        self.inner.waiting.load(Ordering::SeqCst)
    }

    /// The window was hidden or shown (`visibilitychange`): a resting chat
    /// reads the session list again on the return, and doesn't wake.
    pub fn set_hidden(&self, hidden: bool) -> u64 {
        self.call(Call::Visibility { hidden })
    }

    /// [`Self::act`] for the page's own calls: a resting chat keeps them for
    /// its mount and doesn't wake.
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

    /// "Try again" on a session that doesn't open
    /// ([`ChatSnapshot::slow_open`]): asks for it anew. What was sent to it
    /// meanwhile still waits for it.
    pub fn open_again(&self, session: &str) -> u64 {
        self.call(Call::OpenAgain(session.to_owned()))
    }

    /// "+": `createNewSession()`; a resting chat boots a fresh session
    /// (`?new=1`) instead, without resuming the one it rests on.
    pub fn start_fresh(&self) -> u64 {
        self.call(Call::Fresh(Fresh::Plain))
    }

    /// `createNewSession()` (`/clear`, the header's Clear): the new
    /// session's id, or `null`.
    pub fn create_new_session(&self) -> oneshot::Receiver<Value> {
        let (answer, rx) = Answer::new(&self.inner.waiting);
        self.call(Call::Fresh(Fresh::Answered(answer)));
        rx
    }

    /// "Start New Chat With …" and Quick Actions (U18c2):
    /// `createNewSessionWithDraft(draft)`.
    pub fn start_fresh_with_draft(&self, draft: &str) -> u64 {
        self.call(Call::Fresh(Fresh::Draft(draft.to_owned())))
    }

    /// A worktree's Open: `createSessionAt(cwd)`.
    pub fn start_fresh_at(&self, cwd: &str) -> u64 {
        self.call(Call::Fresh(Fresh::At(cwd.to_owned())))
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
pub(crate) fn encode_component(s: &str) -> String {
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
    // As the TS's `restOn`: shown, not bound (`resting()`).
    state.resting_id = Some(session.to_owned());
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

/// The calls of [`read_transcript`] in this process.
#[doc(hidden)]
pub static TRANSCRIPTS_READ: AtomicU64 = AtomicU64::new(0);

/// The transcript route's `messages` (`[]` for a reply that isn't one).
pub async fn read_transcript(transport: &Arc<dyn Transport>, session: &str) -> Vec<Value> {
    TRANSCRIPTS_READ.fetch_add(1, Ordering::Relaxed);
    if let Some(messages) = transport.transcript(session).await {
        return messages;
    }
    let url = format!("/api/sessions/transcript/{}", encode_component(session));
    let Ok(res) = transport.fetch(Request::get(url)).await else {
        return Vec::new();
    };
    if !res.ok() {
        return Vec::new();
    }
    match res.read_json() {
        Ok(Value::Object(mut o)) => match o.remove("messages") {
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// The permission mode `session` would resume in: the Rust server's answer
/// (`GET .../mode?resume=1`). `None` when the server doesn't say (the
/// TS one answers 404 for a session that isn't live).
async fn read_resume_mode(transport: &Arc<dyn Transport>, session: &str) -> Option<Value> {
    let url = format!("/api/sessions/{}/mode?resume=1", encode_component(session));
    let res = transport.fetch(Request::get(url)).await.ok()?;
    if !res.ok() {
        return None;
    }
    res.read_json()
        .ok()?
        .get("mode")
        .filter(|m| m.is_string())
        .cloned()
}

/// Reads `session`'s picture on the runtime, for the chat's task.
fn load_picture(
    transport: &Arc<dyn Transport>,
    session: String,
    tab_id: String,
    tx: &mpsc::UnboundedSender<(String, Arc<ChatState>)>,
) {
    load_picture_read(transport, session, tab_id, tx, None);
}

/// A transcript asked for before its chat was made; `None`: read it again.
pub type EarlyRead = futures::future::BoxFuture<'static, Option<Vec<Value>>>;

/// [`load_picture`], the transcript on its way already.
fn load_picture_read(
    transport: &Arc<dyn Transport>,
    session: String,
    tab_id: String,
    tx: &mpsc::UnboundedSender<(String, Arc<ChatState>)>,
    read: Option<EarlyRead>,
) {
    let (transport, tx) = (transport.clone(), tx.clone());
    tokio::spawn(async move {
        let messages = async {
            let early = match read {
                Some(read) => read.await,
                None => None,
            };
            match early {
                Some(messages) => messages,
                None => read_transcript(&transport, &session).await,
            }
        };
        let (messages, mode) = futures::join!(messages, read_resume_mode(&transport, &session));
        let mut picture = rest_picture(&session, &tab_id, &messages);
        picture.permission_mode = mode;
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

/// The encoded session id of a `!` command's URL
/// (`/api/sessions/<id>/bash`).
pub(crate) fn bash_session(url: &str) -> Option<&str> {
    url.strip_prefix("/api/sessions/")
        .and_then(|rest| rest.strip_suffix("/bash"))
        .filter(|id| !id.is_empty() && !id.contains('/'))
}

/// A mounted machine and the callers it owes a result.
struct Machine {
    driver: Driver<AppEnv>,
    /// Off once the chat has moved to another machine: this one's effects
    /// are no longer the page's.
    on_page: Arc<AtomicBool>,
    /// The results that came in, for [`Machine::settle`].
    resolved: Arc<Mutex<Vec<(u64, Value)>>>,
    owed: HashMap<u64, (Answer, Option<(String, Opening)>)>,
}

impl Machine {
    fn session(&self) -> Option<&str> {
        self.driver
            .state
            .session_id
            .as_deref()
            .filter(|s| !s.is_empty())
    }

    /// Runs `call` as number `seq` if the machine is on its session.
    fn run(&mut self, seq: u64, call: SessionCall) {
        if self.session() != Some(call.session.as_str()) {
            return call.not_sent();
        }
        match call.answer {
            Some((answer, _)) => {
                let opening = call.opening.map(|o| (call.session, o));
                self.owed.insert(seq, (answer, opening));
                self.driver.act_as(seq, call.act);
                self.settle();
            }
            None => self.driver.act(call.act),
        }
    }

    /// Hands out the results that came in; a goal's then sends its opening
    /// message, if the machine is still on its session.
    fn settle(&mut self) {
        loop {
            let resolved = std::mem::take(&mut *self.resolved.lock().unwrap());
            if resolved.is_empty() {
                return;
            }
            for (seq, value) in resolved {
                let Some((answer, opening)) = self.owed.remove(&seq) else {
                    continue;
                };
                let ok = value.get("ok") == Some(&Value::Bool(true));
                answer.send(value);
                let Some((session, o)) = opening else {
                    continue;
                };
                if !ok && !o.if_goal_fails {
                    // `startGoal` returned: no message, no result.
                    drop(o);
                } else if self.session() != Some(session.as_str())
                    || !self.on_page.load(Ordering::SeqCst)
                {
                    o.answer.send(no_session());
                } else {
                    self.owed.insert(seq, (o.answer, None));
                    self.driver.act_as(seq, o.send);
                }
            }
        }
    }

    /// The page is gone: keeps the unmounted machine until its callers have
    /// their results, and its `?prompt=` seed and a card's answer are with
    /// their session.
    async fn finish(mut self) {
        self.settle();
        while (!self.owed.is_empty()
            || self.driver.state.owes_seed()
            || self.driver.state.owes_answer())
            && self.driver.step().await
        {
            self.settle();
        }
    }
}

/// Settles what waited for a tab that won't wake here. A `!` command goes
/// out behind the session's start, which is still on its way
/// ([`claudius_transport::lanes`]).
fn give_up(waking: Option<Waking>, io: &PageIo) {
    for (_, call) in waking.into_iter().flat_map(|w| w.held) {
        match call {
            Held::Act(_) => {}
            Held::Session(c) => c.not_sent(),
            Held::Bash(b) => io.fetch_to(b.req, b.tx),
        }
    }
}

/// When a chat's changes are published: at once on a quiet chat, and at most
/// every [`PUBLISH_EVERY`] on a busy one.
struct Pace {
    /// The last snapshot's time.
    shown: tokio::time::Instant,
    /// When the next one goes out, while a change waits for it.
    due: Option<tokio::time::Instant>,
}

impl Pace {
    /// A snapshot went out at `now`.
    fn from(now: tokio::time::Instant) -> Pace {
        Pace {
            shown: now,
            due: None,
        }
    }

    /// Something changed at `now`: whether to publish it right away.
    fn changed(&mut self, now: tokio::time::Instant) -> bool {
        if self.due.is_some() {
            return false;
        }
        let at = self.shown + PUBLISH_EVERY;
        if now < at {
            self.due = Some(at);
            return false;
        }
        *self = Pace::from(now);
        true
    }
}

/// The chat's task: mount (or rest, U23), then act on calls and run the
/// driver until the handles are gone, then unmount.
#[allow(clippy::too_many_arguments)]
async fn host(
    state: ChatState,
    io: PageIo,
    href: String,
    page: TabPage,
    rest: Option<(String, Option<EarlyRead>)>,
    mut rx: mpsc::UnboundedReceiver<(u64, Call)>,
    snap_tx: watch::Sender<ChatSnapshot>,
    ui_tx: UnboundedSender<Effect>,
) {
    let transport = &io.transport;
    let tab_id = state.my_tab_id.clone();
    let pathname = state.pathname.clone();
    let storage = page.storage;
    let make_machine = |state: ChatState| {
        let env = AppEnv {
            storage: storage.clone(),
        };
        let on_page = Arc::new(AtomicBool::new(true));
        let (ui_tx, shown) = (ui_tx.clone(), on_page.clone());
        let mut driver = Driver::new(state, env, transport.clone(), move |e| {
            // A new session's tab comes, also once this machine is retired.
            let anyway = matches!(e, Effect::SeedElsewhere { .. });
            if anyway || shown.load(Ordering::SeqCst) {
                let _ = ui_tx.unbounded_send(e);
            }
        })
        .with_lanes(io.lanes.clone());
        let resolved: Arc<Mutex<Vec<(u64, Value)>>> = Arc::default();
        let sink = resolved.clone();
        driver.on_resolved(move |seq, _, v| sink.lock().unwrap().push((seq, v)));
        Machine {
            driver,
            on_page,
            resolved,
            owed: HashMap::new(),
        }
    };
    let fresh_state = || {
        let mut s = ChatState::new(tab_id.clone());
        s.pathname = pathname.clone();
        s
    };
    let mut m = make_machine(state);
    let page_load = page.load;
    let hidden = AtomicBool::new(false);
    // Boots the resting chat's machine at the page's URL with `query`; the
    // page's calls that waited for the mount follow.
    let wake = |m: &mut Machine,
                query: &str,
                woken: Woken,
                seq: Option<u64>,
                observed: &mut Vec<ActFn>| {
        let href = wake_href(&href, query);
        let boot = |s: &mut ChatState, env: &mut AppEnv| {
            let href = href.as_str();
            s.mount_woken(Mount { href, page_load }, woken, env)
        };
        match seq {
            Some(seq) => m.driver.act_as(seq, boot),
            None => m.driver.act(boot),
        }
        if hidden.load(Ordering::Relaxed) {
            m.driver.act(|s, env| s.visibility_changed(true, env));
        }
        for f in observed.drain(..) {
            m.driver.act(f);
        }
    };
    let resume = |m: &mut Machine, session: &str, observed: &mut Vec<ActFn>| {
        let query = format!("session={}", encode_component(session));
        wake(m, &query, Woken::Resume, None, observed);
        Waking {
            session: session.to_owned(),
            held: VecDeque::new(),
        }
    };
    let (pic_tx, mut pic_rx) = mpsc::unbounded_channel();
    let mut resting = match rest {
        Some((session, read)) => {
            load_picture_read(transport, session.clone(), tab_id.clone(), &pic_tx, read);
            Some(Resting::on(session))
        }
        None => {
            let href = href.as_str();
            m.driver
                .act(|s, env| s.mount(Mount { href, page_load }, env));
            None
        }
    };
    // The resting picture kept visible while waking until the live replay
    // binds (U23d).
    let mut waking_picture: Option<Resting> = None;
    // The page's own calls while resting, for the mount.
    let mut observed: Vec<ActFn> = Vec::new();
    // The tab that is waking, until its boot binds or fails.
    let mut waking: Option<Waking> = None;
    let mut applied = 0;
    // A shallow copy: the messages stay shared until the machine writes one.
    let publish = |m: &Machine,
                   applied: u64,
                   resting: &Option<Resting>,
                   waking_picture: &Option<Resting>,
                   waking: &Option<Waking>,
                   slow: bool| {
        snap_tx.send_replace(ChatSnapshot {
            state: Arc::new(m.driver.state.clone()),
            applied,
            resting: resting.clone(),
            waking_picture: waking_picture.clone(),
            waking: waking.as_ref().map(|w| w.session.clone()),
            slow_open: slow.then(|| SlowOpen {
                again: waking.is_some() || m.driver.state.catching_up,
            }),
        });
    };
    // Unmounts the running machine (streams, timers) for a new one. What it
    // owes is answered when the replies come.
    let retire = |m: &mut Machine| {
        m.driver.act(|s, _| s.unmount());
        m.on_page.store(false, Ordering::SeqCst);
        let old = std::mem::replace(m, make_machine(fresh_state()));
        tokio::spawn(old.finish());
    };
    // The tab another process owns, as last shown: where a failed "Take
    // over" goes back to.
    let mut owned: Option<(String, ChatState)> = None;
    // Titles a resting tab's save failed for: what to show again.
    let (undo_tx, mut undo_rx) = mpsc::unbounded_channel::<(String, Value)>();
    let mut slow = false;
    publish(&m, applied, &resting, &waking_picture, &waking, slow);
    let mut pace = Pace::from(tokio::time::Instant::now());
    // When the session being opened counts as slow; `None`: none is.
    let mut slow_at: Option<tokio::time::Instant> = None;
    let mut poll = tokio::time::Instant::now() + REST_POLL;
    let mut quitting = std::pin::pin!(io.lanes.quitting());
    let mut quit = false;
    loop {
        let busy = m.driver.busy();
        tokio::select! {
            call = rx.recv() => match call {
                Some((seq, call)) => match call {
                    Call::Observe(f) if resting.is_some() => observed.push(f),
                    Call::Observe(f) => {
                        m.driver.act(f);
                        applied = seq;
                    }
                    Call::Visibility { hidden: now } => {
                        hidden.store(now, Ordering::Relaxed);
                        if resting.is_none() {
                            m.driver.act(move |s, env| s.visibility_changed(now, env));
                        } else if !now {
                            m.driver.act(|s, env| s.refresh_session_list(env));
                        }
                        applied = seq;
                    }
                    Call::Sessions => {
                        m.driver.act(|s, env| s.refresh_session_list(env));
                        applied = seq;
                    }
                    Call::Shown { session, act } => {
                        applied = seq;
                        let picture = match resting.as_mut() {
                            Some(r) => Some(r),
                            None => waking_picture.as_mut(),
                        };
                        match picture {
                            Some(r) => {
                                if r.session == session
                                    && let Some(p) = r.transcript.as_mut()
                                {
                                    act(Arc::make_mut(p), &mut AppEnv::default());
                                }
                            }
                            None if m.session() == Some(session.as_str()) => m.driver.act(act),
                            None => {}
                        }
                    }
                    Call::Rename(r) => {
                        let Rename {
                            session,
                            title,
                            answer,
                        } = r;
                        let unsent = json!({"ok": false, "error": "no active session"});
                        let act: ActFn = Box::new(move |s, env| s.rename_title(&title, env));
                        let mut call = SessionCall {
                            session,
                            act,
                            answer: Some((answer, unsent.clone())),
                            opening: None,
                            show: None,
                            unsent: None,
                        };
                        let asleep = resting.as_mut().filter(|r| r.session == call.session);
                        if let Some(r) = asleep {
                            // The route writes the title to the transcript: a
                            // machine of its own asks for it, unbooted.
                            let mut s = match &r.transcript {
                                Some(p) => ChatState::clone(p),
                                None => fresh_state(),
                            };
                            s.session_id = Some(call.session.clone());
                            s.resting_id = None;
                            let prev = s.session_title.clone();
                            let (answer, _) = call.answer.take().expect("just made");
                            let (relay, result) = Answer::new(&answer.waiting);
                            call.answer = Some((relay, unsent.clone()));
                            let session = call.session.clone();
                            let mut own = make_machine(s);
                            own.run(seq, call);
                            if let Some(p) = r.transcript.as_mut() {
                                Arc::make_mut(p).session_title =
                                    own.driver.state.session_title.clone();
                            }
                            tokio::spawn(own.finish());
                            let undo = undo_tx.clone();
                            tokio::spawn(async move {
                                let v = result.await.unwrap_or(unsent);
                                if v["ok"] != true {
                                    let _ = undo.send((session, prev));
                                }
                                answer.send(v);
                            });
                            applied = seq;
                        } else {
                            match &mut waking {
                                Some(w) if w.session == call.session => {
                                    w.held.push_back((seq, Held::Session(call)));
                                }
                                None if resting.is_none() => {
                                    m.run(seq, call);
                                    applied = seq;
                                }
                                _ => call.not_sent(),
                            }
                        }
                    }
                    Call::RestOn(session) => {
                        applied = seq;
                        if waking.as_ref().is_some_and(|w| w.session == session) {
                            // The strip came back to the tab that is waking.
                        } else if let Some(r) = resting.as_mut() {
                            if r.session != session {
                                load_picture(transport, session.clone(), tab_id.clone(), &pic_tx);
                                *r = Resting::on(session);
                            }
                        } else {
                            // Cutting from awake to resting (U23c): on the cold
                            // tab's disk picture.
                            waking_picture = None;
                            give_up(waking.take(), &io);
                            retire(&mut m);
                            observed.clear();
                            load_picture(transport, session.clone(), tab_id.clone(), &pic_tx);
                            resting = Some(Resting::on(session));
                        }
                    }
                    Call::OpenAgain(session) => {
                        applied = seq;
                        (slow_at, slow) = (None, false);
                        if let Some(w) = waking.take_if(|w| w.session == session) {
                            retire(&mut m);
                            let mut again = resume(&mut m, &session, &mut observed);
                            again.held = w.held;
                            waking = Some(again);
                        } else if waking.is_none() && resting.is_none() && m.session().is_none() {
                            m.driver.act(move |s, env| s.switch_session(&session, env));
                        }
                    }
                    Call::SwitchTo(session) => {
                        applied = seq;
                        (slow_at, slow) = (None, false);
                        if let Some(r) = resting.take() {
                            waking = Some(resume(&mut m, &session, &mut observed));
                            waking_picture = (r.session == session).then(|| r.retried());
                        } else if waking.as_ref().is_none_or(|w| w.session != session) {
                            waking_picture = None;
                            give_up(waking.take(), &io);
                            m.driver.act(move |s, env| s.switch_session(&session, env));
                        }
                    }
                    Call::Fresh(kind) => {
                        applied = seq;
                        (slow_at, slow) = (None, false);
                        waking_picture = None;
                        give_up(waking.take(), &io);
                        let asleep = resting.take().is_some();
                        let (woken, answer) = match kind {
                            Fresh::Plain => (Woken::New, None),
                            Fresh::Answered(a) => (Woken::New, Some(a)),
                            Fresh::Draft(d) => (Woken::Draft(d), None),
                            Fresh::At(cwd) => (Woken::At(cwd), None),
                        };
                        let by = answer.is_some().then_some(seq);
                        if let Some(a) = answer {
                            m.owed.insert(seq, (a, None));
                        }
                        if asleep {
                            wake(&mut m, "new=1", woken, by, &mut observed);
                        } else {
                            let create = move |s: &mut ChatState, env: &mut AppEnv| match woken {
                                Woken::Draft(d) => s.create_new_session_with_draft(&d, env),
                                Woken::At(cwd) => s.create_session_at(&cwd, env),
                                Woken::New | Woken::Resume => s.create_new_session(env),
                            };
                            match by {
                                Some(seq) => m.driver.act_as(seq, create),
                                None => m.driver.act(create),
                            }
                        }
                    }
                    Call::Act(f) => {
                        if let Some(r) = resting.take() {
                            waking = Some(resume(&mut m, &r.session, &mut observed));
                            waking_picture = Some(r.retried());
                        }
                        match &mut waking {
                            Some(w) => w.held.push_back((seq, Held::Act(f))),
                            None => {
                                m.driver.act(f);
                                applied = seq;
                            }
                        }
                    }
                    Call::Session(mut call) => {
                        if let Some(r) = resting.take_if(|r| r.session == call.session) {
                            waking = Some(resume(&mut m, &r.session, &mut observed));
                            waking_picture = Some(r.retried());
                        }
                        match &mut waking {
                            Some(w) if w.session == call.session => {
                                if let Some(f) = call.show.take()
                                    && let Some(r) =
                                        waking_picture.as_mut().filter(|r| r.session == w.session)
                                {
                                    r.show(f);
                                }
                                w.held.push_back((seq, Held::Session(call)));
                            }
                            // Another session's: a resting chat stays asleep.
                            Some(_) => call.not_sent(),
                            None if resting.is_some() => call.not_sent(),
                            None => {
                                m.run(seq, call);
                                applied = seq;
                            }
                        }
                    }
                    Call::Bash(b) => {
                        let of = |s: &str| bash_session(&b.req.url) == Some(&*encode_component(s));
                        if let Some(r) = resting.take_if(|r| of(&r.session)) {
                            waking = Some(resume(&mut m, &r.session, &mut observed));
                            waking_picture = Some(r.retried());
                        }
                        match &mut waking {
                            Some(w) if of(&w.session) => {
                                w.held.push_back((seq, Held::Bash(b)));
                            }
                            _ => {
                                io.fetch_to(b.req, b.tx);
                                applied = applied.max(seq);
                            }
                        }
                    }
                },
                None => break,
            },
            _ = m.driver.step(), if busy => {}
            // The app quits before the tab woke: what waits for it isn't
            // sent, and goes to the draft (GF724, GF727).
            () = &mut quitting, if waking.is_some() && !quit => {
                quit = true;
                give_up(waking.take(), &io);
            }
            // The other tabs' dots follow their sessions at rest too.
            _ = tokio::time::sleep_until(poll) => {
                poll = tokio::time::Instant::now() + REST_POLL;
                let list = &m.driver.state.sessions;
                let ask = list.is_empty() || list.iter().any(|s| s["status"] == "running");
                if resting.is_some() && !hidden.load(Ordering::Relaxed) && ask {
                    m.driver.act(|s, env| s.refresh_session_list(env));
                } else {
                    continue;
                }
            }
            Some((session, picture)) = pic_rx.recv() => {
                if let Some(r) = resting.as_mut().filter(|r| r.session == session) {
                    r.landed(picture);
                } else if let Some(w) = waking_picture.as_mut().filter(|w| w.session == session) {
                    w.landed(picture);
                }
            }
            Some((session, title)) = undo_rx.recv() => {
                let picture = resting.as_mut().or(waking_picture.as_mut());
                if let Some(r) = picture.filter(|r| r.session == session)
                    && let Some(p) = r.transcript.as_mut()
                {
                    if let Some(base) = r.shows.base.as_mut() {
                        Arc::make_mut(base).session_title = title.clone();
                    }
                    Arc::make_mut(p).session_title = title;
                }
            }
            _ = tokio::time::sleep_until(slow_at.unwrap_or_else(tokio::time::Instant::now)), if slow_at.is_some() && !slow => {
                slow = true;
            }
            _ = tokio::time::sleep_until(pace.due.unwrap_or(pace.shown)), if pace.due.is_some() => {
                publish(&m, applied, &resting, &waking_picture, &waking, slow);
                pace = Pace::from(tokio::time::Instant::now());
                continue;
            }
        }
        if waking.is_some() && boot_settled(&m.driver.state) {
            let w = waking.take().expect("checked");
            if let Some((seq, _)) = w.held.back() {
                // The strip may have asked for this tab again meanwhile.
                applied = applied.max(*seq);
            }
            if m.session() == Some(w.session.as_str()) {
                for (seq, call) in w.held {
                    match call {
                        Held::Act(f) => m.driver.act(f),
                        Held::Session(c) => m.run(seq, c),
                        Held::Bash(b) => io.fetch_to(b.req, b.tx),
                    }
                }
            } else if m.session().is_none() {
                // The resume failed (GF302): the tab rests again, with the
                // error, instead of leaving a page with no chat.
                let error = m.driver.state.create_error.clone();
                let mut r = waking_picture.take().unwrap_or_else(|| {
                    load_picture(transport, w.session.clone(), tab_id.clone(), &pic_tx);
                    Resting::on(w.session.clone())
                });
                r.failed(error);
                resting = Some(r);
                retire(&mut m);
                give_up(Some(w), &io);
            } else {
                give_up(Some(w), &io);
            }
        }
        if resting.is_none() && waking.is_none() {
            let s = &m.driver.state;
            if m.session().is_some() {
                owned = (s.resting() && s.is_owned_elsewhere())
                    .then(|| (s.session_id.clone().unwrap_or_default(), s.clone()));
            } else if s.create_error.is_some()
                && let Some((session, mut picture)) = owned.take()
            {
                // "Take over" failed: back on the tab, whose next resume
                // says again who owns it.
                picture.owned_elsewhere = Some(Value::Null);
                let error = s.create_error.clone();
                let mut r = Resting::on(session);
                r.transcript = Some(Arc::new(picture));
                r.failed(error);
                resting = Some(r);
                retire(&mut m);
            }
        } else {
            owned = None;
        }
        let opening = waking.is_some()
            || resting.is_none() && m.session().is_none() && m.driver.state.create_error.is_none();
        if !opening {
            (slow_at, slow) = (None, false);
        } else if slow_at.is_none() {
            slow_at = Some(tokio::time::Instant::now() + SLOW_OPEN);
        }
        m.settle();
        if let Some(w) = &waking_picture
            && wake_picture_done(&m.driver.state, &w.session)
        {
            waking_picture = None;
        }
        if pace.changed(tokio::time::Instant::now()) {
            publish(&m, applied, &resting, &waking_picture, &waking, slow);
        }
    }
    give_up(waking.take(), &io);
    if resting.is_none() {
        m.driver.act(|s, _| s.unmount());
    }
    publish(&m, applied, &resting, &waking_picture, &waking, slow);
    drop(snap_tx);
    m.finish().await;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use claudius_client::state::ChatState;
    use serde_json::json;

    use super::{ChatSnapshot, ChatSync, LiveChat, PUBLISH_EVERY, Pace, bound_tab_state};
    use crate::data::ActiveSessionState;

    /// GP35.
    #[test]
    fn a_hundred_changes_in_a_frame_are_two_snapshots() {
        let start = tokio::time::Instant::now();
        let quiet = start + PUBLISH_EVERY * 30;
        let mut pace = Pace::from(start);
        assert!(pace.changed(quiet), "the first change goes out at once");
        for i in 1..100 {
            assert!(!pace.changed(quiet + PUBLISH_EVERY * i / 100));
        }
        assert_eq!(pace.due, Some(quiet + PUBLISH_EVERY));
    }

    fn snap(session: Option<&str>, applied: u64) -> ChatSnapshot {
        let mut state = ChatState::new("tab-0");
        state.session_id = session.map(str::to_owned);
        ChatSnapshot {
            state: Arc::new(state),
            applied,
            resting: None,
            waking_picture: None,
            waking: None,
            slow_open: None,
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

    /// GF392: a click on the tab the chat left goes back to it, once; one
    /// made before the chat mounted, or while it boots, moves nothing.
    #[test]
    fn a_pick_goes_back_to_the_tab_the_chat_left() {
        let mut sync = ChatSync::new(Some("a".into()));
        assert_eq!(sync.on_pick(3, Some("a"), &snap(None, 0)), None);
        assert_eq!(sync.on_pick(4, Some("a"), &snap(None, 0)), None);
        assert_eq!(sync.on_snapshot(&snap(Some("a"), 0)), None);
        assert_eq!(sync.on_pick(5, Some("a"), &snap(Some("a"), 0)), None);
        // "+", held back.
        assert_eq!(sync.on_pick(5, Some("a"), &snap(None, 1)), None);
        assert_eq!(sync.on_pick(6, Some("a"), &snap(None, 1)), Some("a".into()));
        sync.switching(2);
        assert_eq!(sync.on_pick(7, Some("a"), &snap(None, 1)), None);
        assert_eq!(sync.on_pick(8, Some("a"), &snap(None, 2)), None);
        // That failed: the next click tries again.
        let mut err = ChatState::new("tab-0");
        err.create_error = Some("boom".into());
        err.catching_up = false;
        let err = ChatSnapshot {
            state: Arc::new(err),
            ..snap(None, 2)
        };
        assert_eq!(sync.on_pick(9, Some("a"), &err), Some("a".into()));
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
    fn a_bash_url_names_its_session() {
        use super::bash_session;
        assert_eq!(bash_session("/api/sessions/s%201/bash"), Some("s%201"));
        for url in [
            "/api/sessions/s1/prompt-draft",
            "/api/sessions//bash",
            "/api/sessions/s1/x/bash",
            "/api/other/s1/bash",
            "/api/sessions/s1/bash/x",
        ] {
            assert_eq!(bash_session(url), None, "{url}");
        }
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
