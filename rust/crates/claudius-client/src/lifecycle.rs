//! Mount, boot, switch and create (U01k): how a chat pane gets a session.
//!
//! - **Mount** ([`ChatState::mount`]): the hook's mount effects, in their
//!   order: the 30 s poll, then the boot. The boot reads `?new=1`,
//!   `?session=`, `?at=` and `?prompt=` off the page URL; `?new=1` strips the
//!   session params (`replaceState`). Without a `?session=` it asks
//!   `/api/sessions/open-tabs` for the last active tab. A session to resume
//!   goes through the crash-loop guard (`boot_guard`): a session whose last
//!   boot never rendered is skipped (the "didn't open last time" notice,
//!   [`SkippedBoot`]), else this boot is marked. Then `createSession` resumes
//!   it, or creates a fresh one in the default cwd. Once that resolves, a
//!   skipped boot is pinned to the fresh session, and a `?prompt=` seed is
//!   stripped from the URL and POSTed to `/input` once the turn is idle.
//! - **createSession**: supersede any switch in flight (`switchGen`), close
//!   the stream, unbind, `resetState`, show "Catching up…" for a resume,
//!   and `POST /api/sessions`; on success bind the id, take the reply's
//!   `cwd` and refresh the session list. A failure (connection lost, an
//!   HTTP error with the route's `{ error, name }`, a reply that isn't
//!   JSON) goes to `errors` and `createError`. `createNewSession` (the
//!   promise's id), `createSessionAt` and `createNewSessionWithDraft` call it.
//! - **switchSession**: the same cut, then `POST /api/sessions { resume }`,
//!   bind and refresh, unless a newer transition started meanwhile. A
//!   failed POST still binds; a 409 rests on the session read-only (U23a);
//!   an OK reply's `openElsewhere` is kept for the session (CC 2.1.354, as
//!   `createSession`'s is): [`ChatState::open_elsewhere_notice`].
//! - **Commit effects**: what the hook's `useEffect`s do after a render
//!   that changed their inputs. A new bound session seeds the suggested /
//!   goal badge sets (`/suggested-messages`, `/goal-messages`, dropped if
//!   the session changes before they land); on a chat route (`/`,
//!   `/wks_<hex>`, `/customize/cust_<hex>/chat`) the URL writer reflects it
//!   as `?session=<id>` (dropping `?at=`) after 500 ms, unless a navigation
//!   started meanwhile ([`ChatState::navigation_intent`]) or the page left
//!   the chat route; a replayed session clears its boot marker
//!   (`clearBootAttemptFor`); and the skipped-boot notice is dropped for
//!   good once another session is bound. Every input ends with the
//!   commit's check.
//! - `openSkippedBootSession` ("Open anyway": the force flag, then a page
//!   load at `?session=<skipped>`), `dismissSkippedBootSession`, the
//!   `refreshSessions` action, and the unmount cleanup.
//!
//! Not ported: the legacy `sessionStorage` queue migration
//! (`migrateLegacySessionStorageQueue`, `claudius.queue.<id>`): it drains
//! what the pre-server-queue web client stashed, which a native client
//! never wrote.

use claudius_core::peer_source::OpenElsewhereInfo;
use serde_json::{Map, Value, json};

use crate::apply::Cx;
use crate::boot_guard::{
    BOOT_FORCE_KEY, SkippedBoot, clear_boot_attempt_for, consume_forced_resume, mark_boot_attempt,
    scope_skipped_boot, should_skip_resume,
};
use crate::effect::{Action, Effect, FetchOutcome};
use crate::effort_wait::NO_EFFORT_WAIT;
use crate::env::with_storage;
use crate::event::ServerEvent;
use crate::state::{AfterRefresh, ChatState, PromptSeed, SessionRecap, Then, TimerFn};
use crate::text::{prop, to_js_string, truthy};
use crate::{ClientEnv, JsRecord, JsThrow};

/// What the page hands the hook at mount.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mount<'a> {
    /// `window.location.href`: the boot reads its `?session=`, `?at=`,
    /// `?new=` and `?prompt=`.
    pub href: &'a str,
    /// `performance.timeOrigin`: this page load's id for the boot guard.
    pub page_load: f64,
}

/// Which context a chat surface belongs to (`lib/shared/chat-window-path.ts`
/// / `lib/client/open-tabs-scope.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatContextKind {
    Workspace,
    Customization,
}

/// The workspace or customization a chat page is showing (`ChatContextRef` in
/// `lib/client/open-tabs-scope.ts`, `4d2c5d62`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatContextRef {
    pub kind: ChatContextKind,
    pub id: String,
}

/// Split-view pane mount option (`opts.pane` in `useSession`, `a109c7bc`):
/// boots straight into `session_id` (or a fresh session when `None`),
/// ignores URL params and the boot guard, never writes `?session=`, and
/// never broadcasts `claudius:session-bound`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneBoot {
    pub session_id: Option<String>,
}

/// `/api/sessions/open-tabs` scoped to `ctx` (`openTabsUrl` in
/// `lib/client/open-tabs-scope.ts`, `4d2c5d62`). No context (or empty id)
/// returns the unscoped URL.
pub fn open_tabs_url(ctx: Option<&ChatContextRef>) -> String {
    let Some(ctx) = ctx.filter(|c| !c.id.is_empty()) else {
        return "/api/sessions/open-tabs".into();
    };
    let key = match ctx.kind {
        ChatContextKind::Customization => "customizationId",
        ChatContextKind::Workspace => "workspaceId",
    };
    let encoded =
        claudius_core::js_string::encode_uri_component(&ctx.id).unwrap_or_else(|| ctx.id.clone());
    format!("/api/sessions/open-tabs?{key}={encoded}")
}

/// How often, and for how long, a lost seed's draft is tried again.
const SEED_RETRY_MS: f64 = 2_000.;
const SEED_KEEP_MS: f64 = 5. * 60_000.;

/// A lifecycle fetch's continuation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LifeThen {
    /// The boot's `/api/sessions/open-tabs` lookup.
    OpenTabs {
        at: Option<String>,
        seed: Option<String>,
    },
    /// U23b: the boot's `GET /api/sessions` for the strip's restored tab
    /// `resume`: a session the server holds resumes, else the chat rests.
    LiveCheck {
        resume: String,
        at: Option<String>,
        seed: Option<String>,
    },
    /// `createSession`'s POST, for the transition `seq`; `resume` is
    /// `opts.resume` when it's a non-empty string (U23a: a 409 rests on it).
    Create {
        seq: u64,
        by: CreateBy,
        resume: Option<String>,
    },
    /// U23b: `restOn`'s transcript read, for the transition `seq`; `after`
    /// is the create that awaits it, if any.
    Transcript {
        seq: u64,
        id: String,
        after: Option<CreateBy>,
    },
    /// `switchSession`'s wake POST.
    Switch { seq: u64, id: String },
    /// `bindToSession`'s `/advisor` read.
    Advisor { id: String },
    /// A badge seed (`/goal-messages` when `goal`, else
    /// `/suggested-messages`), from the commit `seq`.
    Badges { goal: bool, seq: u64 },
    /// The `?prompt=` seed's `/input` POST (no `.catch`).
    SeedInput { session: String, text: String },
    /// The draft a seed that didn't arrive is kept as.
    SeedDraft { seed: PromptSeed },
    /// The session's own draft, read before that.
    SeedDraftRead { seed: PromptSeed },
}

/// Who awaits a `createSession`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CreateBy {
    /// The boot, with the session it skipped and the `?prompt=` seed.
    Boot {
        skipped: Option<String>,
        seed: Option<String>,
    },
    /// `createNewSession()`, whose promise has the id.
    NewSession,
    /// `createSessionAt` / `createNewSessionWithDraft` (void), and
    /// `takeOver`'s resume (U23a).
    Quiet,
    /// U23b: `wake()`, for the act that woke the resting tab, which runs
    /// on the woken session (or gives up without one).
    Wake(WakeThen),
}

/// U23b: the act a resting tab woke for (`id = await wake()` in each), run
/// once the resume resolves.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WakeThen {
    Send {
        text: String,
        images: Option<Vec<crate::queue::SendImage>>,
        opts: crate::queue::SendOpts,
    },
    Enqueue {
        text: String,
        images: Option<Vec<crate::AttachedImage>>,
    },
    PermissionMode(String),
    /// `enter_plan_mode`.
    EnterPlan,
    Model {
        m: Option<String>,
        source: Option<String>,
    },
    Effort {
        level: String,
        session_only: bool,
    },
}

/// A create whose session is bound, waiting for its list refresh.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Created {
    by: CreateBy,
    id: String,
}

/// The URL writer's armed write: its timer, the session it reflects,
/// whether an anchor/Navigation-API navigation started since (`navigated`),
/// and the `navIntentSeq` captured when the wait started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlWrite {
    timer: crate::effect::TimerId,
    session: String,
    navigated: bool,
    intent_seq_at_start: (u64, u64),
}

/// What the effects saw at the last commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Committed {
    session_id: Option<String>,
    pathname: Option<String>,
    /// U23b: `restingId`, one of the URL writer's inputs.
    resting_id: Option<String>,
    replaying: bool,
    /// Bumped each time the badge effects re-run (their cleanup's
    /// `cancelled`).
    badges_gen: u64,
}

const PREFIX: &str = "create session failed";

/// `sessionStartConnectionLost()`.
fn session_start_connection_lost() -> String {
    format!("{PREFIX}: connection lost \u{2014} couldn't reach Claudius")
}

/// `sessionStartHttpError(status, detail)`: `detail?.trim()` throws on a
/// truthy non-string (the route's `error` as sent, without a `name`).
fn session_start_http_error(status: u16, detail: Option<&Value>) -> Result<String, JsThrow> {
    let d = match detail {
        None => None,
        Some(Value::String(s)) => Some(claudius_agent::js::trim(s).to_owned()),
        Some(_) => return Err(JsThrow::type_error("detail?.trim is not a function")),
    };
    let d = d.filter(|d| !d.is_empty());
    Ok(match (status >= 500, d) {
        (true, Some(d)) => format!("{PREFIX}: server error ({status}) \u{2014} {d}"),
        (true, None) => format!("{PREFIX}: server error ({status})"),
        (false, Some(d)) => format!("{PREFIX}: {d}"),
        (false, None) => format!("{PREFIX}: {status}"),
    })
}

/// `new URL(href)` with its search params edited, as `url.toString()`; an
/// href that doesn't parse is `None` (the TS's `catch { /* ignore */ }`).
/// URLSearchParams re-serializes the whole query on every edit, and an
/// empty one drops the `?`.
fn edit_query(href: &str, f: impl FnOnce(&mut Vec<(String, String)>)) -> Option<String> {
    let mut url = url::Url::parse(href).ok()?;
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    f(&mut pairs);
    if pairs.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(&pairs);
    }
    Some(url.to_string())
}

/// `searchParams.delete(key)`.
fn delete(pairs: &mut Vec<(String, String)>, key: &str) {
    pairs.retain(|(k, _)| k != key);
}

/// `searchParams.set(key, value)`: the first `key` takes the value and the
/// others go, or it is appended.
fn set(pairs: &mut Vec<(String, String)>, key: &str, value: &str) {
    let mut seen = false;
    pairs.retain_mut(|(k, v)| {
        if k != key {
            return true;
        }
        let first = !seen;
        seen = true;
        if first {
            *v = value.to_owned();
        }
        first
    });
    if !seen {
        pairs.push((key.to_owned(), value.to_owned()));
    }
}

fn is_lower_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `isChatWindowPath` (`lib/shared/chat-window-path.ts`, `a109c7bc`):
/// `/wks_<hex>/chat/?` or `/customize/cust_<hex>/chat/window/?`.
pub fn is_chat_window_path(path: &str) -> bool {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    if let Some(rest) = trimmed
        .strip_prefix("/wks_")
        .and_then(|r| r.strip_suffix("/chat"))
    {
        return is_lower_hex(rest);
    }
    trimmed
        .strip_prefix("/customize/cust_")
        .and_then(|r| r.strip_suffix("/chat/window"))
        .is_some_and(is_lower_hex)
}

/// `isSessionUrlPath` (`lib/shared/chat-window-path.ts`, `a109c7bc`):
/// the routes whose page reflects its bound session as `?session=` —
/// `/`, `/wks_<hex>/?`, `/customize/cust_<hex>/chat/?`, and the detached
/// chat window paths ([`is_chat_window_path`]).
pub fn is_session_url_path(path: &str) -> bool {
    if path == "/" || is_chat_window_path(path) {
        return true;
    }
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    if let Some(id) = trimmed.strip_prefix("/wks_") {
        return is_lower_hex(id);
    }
    trimmed
        .strip_prefix("/customize/cust_")
        .and_then(|rest| rest.strip_suffix("/chat"))
        .is_some_and(is_lower_hex)
}

/// `searchParams.get(key) || undefined`.
fn param(href: &str, key: &str) -> Option<String> {
    let url = url::Url::parse(href).ok()?;
    let v = url
        .query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned());
    v.filter(|v| !v.is_empty())
}

/// A truthy string id (`if (!id)` lets `""` through as unbound).
fn bound(id: &Option<String>) -> Option<String> {
    id.clone().filter(|id| !id.is_empty())
}

/// What a chat resting on a restored tab boots into (GF176).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Woken {
    /// The user acted in the tab: resume it (the URL's `?session=`). As the
    /// TS's `wake()`, this neither reads nor writes the crash-loop guard's
    /// marker, which is about a page that boots on its own.
    Resume,
    /// `createNewSession()` (the URL's `?new=1`), its id the caller's.
    New,
    /// `createNewSessionWithDraft(draftText)` (`?new=1`).
    Draft(String),
    /// `createSessionAt(cwd)` (`?new=1`).
    At(String),
}

impl ChatState {
    /// [`Self::mount`] of a chat that rested on a restored tab, by what the
    /// user did in it.
    pub fn mount_woken(
        &mut self,
        m: Mount<'_>,
        woken: Woken,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        self.boot_as = Some(woken);
        let out = self.mount(m, env);
        self.boot_as = None;
        out
    }

    /// The hook's mount (its effects in order): arm the 30 s poll, then
    /// boot (see the module docs).
    pub fn mount(&mut self, m: Mount<'_>, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        self.location = m.href.to_owned();
        self.page_load = m.page_load;
        // Frozen at mount (lazy `useState` in `use-session.ts`, `a109c7bc`).
        self.pane_boot = self.pane.clone();
        self.restore_last_active_boot = self.restore_last_active;
        self.committed = Some(Committed {
            session_id: self.session_id.clone(),
            pathname: self.pathname.clone(),
            resting_id: self.resting_id.clone(),
            replaying: self.replaying,
            badges_gen: 0,
        });
        self.set_timer(&mut cx.out, TimerFn::SessionsPoll, 30_000.0, true);
        self.boot(&mut cx);
        self.commit(&mut cx);
        cx.out
    }

    /// True when this hook instance is a split-view pane (`isPane` in
    /// `use-session.ts`, frozen at `mount()`).
    pub fn is_pane(&self) -> bool {
        if self.committed.is_some() || self.unmounted {
            self.pane_boot.is_some()
        } else {
            self.pane.is_some()
        }
    }

    /// The unmount cleanups, in the hook's order: the badge seeds are
    /// cancelled, the poll stops, and the boot's cleanup supersedes any
    /// transition in flight, closes the stream and disarms the recovery and
    /// badge timers. The commit effects, the visibility listener and the
    /// stream callbacks stop running after it.
    pub fn unmount(&mut self) -> Vec<Effect> {
        let mut out = Vec::new();
        self.committed = None;
        if let Some(w) = self.url_write.take() {
            self.clear_timer(&mut out, w.timer);
        }
        let polls: Vec<_> = self
            .armed_timers()
            .filter(|(_, f)| *f == TimerFn::SessionsPoll)
            .map(|(id, _)| id)
            .collect();
        for id in polls {
            self.clear_timer(&mut out, id);
        }
        self.unmounted = true;
        self.switch_gen += 1;
        if let Some(es) = self.event_source {
            self.close_stream(es, &mut out);
        }
        // The seed is its session's, whether or not the page is still there.
        if let Some(seed) = self.prompt_seed.take() {
            self.send_seed(seed.session, seed.text, &mut out);
        }
        // A closed `EventSource` fires nothing more: a callback the host
        // still delivers is for a stream the machine no longer knows.
        self.streams.clear();
        self.cancel_stream_recovery(&mut out);
        if let Some(t) = self.badge_timer.take() {
            self.clear_timer(&mut out, t);
        }
        out
    }

    /// The page navigated without the machine (a router push): the new
    /// `window.location.href`, which the boot, the URL writer and "Open
    /// anyway" read.
    pub fn set_location(&mut self, href: impl Into<String>) {
        self.location = href.into();
    }

    /// A render with a new committed route (`usePathname()`): the URL
    /// writer re-runs.
    pub fn set_pathname(&mut self, pathname: Option<&str>, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        self.pathname = pathname.map(str::to_owned);
        self.commit(&mut cx);
        cx.out
    }

    /// The user or the app started a navigation (an anchor click, a
    /// Navigation API `navigate`): a pending `?session=` write is dropped.
    pub fn navigation_intent(&mut self) {
        if let Some(w) = &mut self.url_write {
            w.navigated = true;
        }
    }

    /// `markNavigating()` (`lib/client/nav-intent.ts`, `7840b6aa` /
    /// `265e4aca`): bump the monotonic navigation-intent sequence before a
    /// programmatic `router.push` / `router.replace` (e.g. a slash command
    /// like `/usage` or `/rate-limit-options`), so any pending `?session=`
    /// write armed before this call cancels when its 500 ms timer fires.
    pub fn mark_navigating(&mut self) -> u64 {
        self.nav_intent_seq = self.nav_intent_seq.wrapping_add(1);
        self.nav_intent_seq
    }

    /// `navIntentSeq()` (`lib/client/nav-intent.ts`).
    pub fn nav_intent_seq(&self) -> u64 {
        self.nav_intent_seq
    }

    /// The URL writer's timer: write `?session=` (and drop `?at=`) unless a
    /// navigation started, the page left the chat route, or it's there.
    pub(crate) fn url_write_fired(&mut self, cx: &mut Cx<'_>) {
        let Some(w) = self.url_write.take() else {
            return;
        };
        if w.navigated || (self.nav_intent_seq, cx.env.nav_intent_seq()) != w.intent_seq_at_start {
            return;
        }
        let Ok(url) = url::Url::parse(&self.location) else {
            return;
        };
        if !is_session_url_path(url.path()) {
            return;
        }
        let current = url
            .query_pairs()
            .find(|(k, _)| k == "session")
            .map(|(_, v)| v.into_owned());
        if current.as_deref() == Some(w.session.as_str())
            && !url.query_pairs().any(|(k, _)| k == "at")
        {
            return;
        }
        let href = self.location.clone();
        if let Some(next) = edit_query(&href, |q| {
            set(q, "session", &w.session);
            delete(q, "at");
        }) {
            self.replace_url(next, cx);
        }
    }

    /// `switchSession(id)`: cut the outgoing session, wake `id` on the
    /// server, then bind it (unless a newer transition started).
    pub fn switch_session(&mut self, id: &str, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let live = self.session_ref();
        if live.as_deref() == Some(id) {
            return cx.out;
        }
        // U23b: the tab this chat already rests on stays resting.
        if live.is_none() && self.resting_id.as_deref() == Some(id) {
            return cx.out;
        }
        self.switch_gen += 1;
        let seq = self.switch_gen;
        self.cut_session(&mut cx);
        self.clear_resting();
        self.catching_up = true;
        let body = claudius_core::js_string::stringify(&json!({ "resume": id }));
        self.fetch(
            &mut cx,
            "POST",
            "/api/sessions".into(),
            vec![("Content-Type", "application/json")],
            Some(body),
            Then::Life(LifeThen::Switch {
                seq,
                id: id.to_owned(),
            }),
        );
        self.commit(&mut cx);
        cx.out
    }

    /// `createNewSession()`: a fresh session in the default cwd; its
    /// promise's id (or `null`) is an [`Action::CreateNewSession`].
    pub fn create_new_session(&mut self, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let opts = self.default_cwd_opts();
        self.create_session(opts, CreateBy::NewSession, &mut cx);
        self.commit(&mut cx);
        cx.out
    }

    /// `createSessionAt(cwd)`.
    pub fn create_session_at(&mut self, cwd: &str, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let mut opts = Map::new();
        opts.insert("cwd".into(), json!(cwd));
        self.create_session(opts, CreateBy::Quiet, &mut cx);
        self.commit(&mut cx);
        cx.out
    }

    /// `createNewSessionWithDraft(draftText)`: a fresh session whose
    /// composer the server seeds with the draft.
    pub fn create_new_session_with_draft(
        &mut self,
        draft: &str,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let opts = self.draft_opts(draft);
        self.create_session(opts, CreateBy::Quiet, &mut cx);
        self.commit(&mut cx);
        cx.out
    }

    fn draft_opts(&self, draft: &str) -> Map<String, Value> {
        let mut opts = Map::new();
        if !draft.is_empty() {
            opts.insert("initialDraftText".into(), json!(draft));
        }
        opts.extend(self.default_cwd_opts());
        opts
    }

    /// `openSkippedBootSession()` ("Open anyway"): flag the skipped session
    /// as forced for the next boot and load the page at it.
    pub fn open_skipped_boot_session(&mut self, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let Some(id) = self.skipped_boot_session() else {
            return Vec::new();
        };
        with_storage(env, |s| {
            let _ = s.set_item(BOOT_FORCE_KEY, &id);
        });
        let Some(url) = edit_query(&self.location, |q| {
            delete(q, "new");
            set(q, "session", &id);
        }) else {
            return Vec::new();
        };
        vec![Effect::AssignUrl { url }]
    }

    /// `dismissSkippedBootSession()`.
    pub fn dismiss_skipped_boot_session(&mut self) {
        self.skipped_boot = None;
    }

    /// `dismissOpenElsewhere()` (CC 2.1.354): the notice's ×.
    pub fn dismiss_open_elsewhere(&mut self) {
        self.dismissed_elsewhere = self.open_elsewhere.take();
    }

    /// The server saw the chat open in another program, or closed there
    /// (GF1034). A tab that connects again hears of it again: a notice closed
    /// for that program stays closed.
    pub(crate) fn on_open_elsewhere(&mut self, info: Option<&Value>) {
        let id = self.session_ref();
        let found = OpenElsewhereInfo::parse(info).zip(id);
        self.open_elsewhere = found.map(|(info, id)| (id, info));
        if self.open_elsewhere.is_none() {
            self.dismissed_elsewhere = None;
        } else if self.open_elsewhere == self.dismissed_elsewhere {
            self.open_elsewhere = None;
        }
    }

    /// The `refreshSessions()` action: its promise's merged list is an
    /// [`Action::RefreshSessions`].
    pub fn refresh_session_list(&mut self, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        self.refresh_sessions(AfterRefresh::Resolve, &mut cx);
        cx.out
    }

    // ---------------------------------------------------------- the boot

    fn boot(&mut self, cx: &mut Cx<'_>) {
        if let Some(pane) = self.pane_boot.clone() {
            // A split-view pane boots from its prop alone — URL params,
            // open-tabs lookup, and the crash-loop guard all belong to the
            // main chat (`a109c7bc`).
            let resume = pane.session_id.filter(|s| !s.is_empty());
            self.continue_boot(resume, None, None, false, cx);
            return;
        }
        let href = self.location.clone();
        let force_new = param(&href, "new").as_deref() == Some("1");
        let resume = (!force_new).then(|| param(&href, "session")).flatten();
        let at = (!force_new).then(|| param(&href, "at")).flatten();
        let seed = param(&href, "prompt");
        if force_new
            && let Some(url) = edit_query(&href, |q| {
                for k in ["new", "session", "at"] {
                    delete(q, k);
                }
            })
        {
            self.replace_url(url, cx);
        }
        match self.boot_as.clone() {
            None | Some(Woken::Resume) => {}
            Some(Woken::New) => {
                let opts = self.default_cwd_opts();
                return self.create_session(opts, CreateBy::NewSession, cx);
            }
            Some(Woken::Draft(draft)) => {
                let opts = self.draft_opts(&draft);
                return self.create_session(opts, CreateBy::Quiet, cx);
            }
            Some(Woken::At(cwd)) => {
                let opts = Map::from_iter([("cwd".to_owned(), json!(cwd))]);
                return self.create_session(opts, CreateBy::Quiet, cx);
            }
        }
        if resume.is_none() && !force_new && self.restore_last_active_boot {
            let url = open_tabs_url(self.context.as_ref());
            self.fetch(
                cx,
                "GET",
                url,
                Vec::new(),
                None,
                Then::Life(LifeThen::OpenTabs { at, seed }),
            );
            return;
        }
        self.continue_boot(resume, at, seed, false, cx);
    }

    /// The boot after the open-tabs lookup: the crash-loop guard, then the
    /// create. `restored`: `resume` is the strip's saved tab, not one the
    /// URL asked for (U23b: it rests unless the server holds it).
    fn continue_boot(
        &mut self,
        mut resume: Option<String>,
        at: Option<String>,
        seed: Option<String>,
        restored: bool,
        cx: &mut Cx<'_>,
    ) {
        if self.unmounted {
            return;
        }
        let mut resume_at = at;
        let mut skipped = None;
        // The guard's markers and its "open a fresh session instead" fallback
        // are about the page boot; a pane opening a tab isn't one
        // (`a109c7bc`), nor is waking a resting tab (GF176).
        if !self.is_pane()
            && self.boot_as.is_none()
            && let Some(r) = resume.clone()
        {
            let load = self.page_load;
            let forced = with_storage(cx.env, |s| consume_forced_resume(&r, s));
            let now = cx.env.now_ms();
            if with_storage(cx.env, |s| should_skip_resume(&r, s, now, forced, load)) {
                self.skipped_boot = Some(SkippedBoot {
                    id: r.clone(),
                    fresh_id: None,
                });
                skipped = Some(r);
                resume = None;
                resume_at = None;
                let href = self.location.clone();
                if let Some(url) = edit_query(&href, |q| {
                    delete(q, "session");
                    delete(q, "at");
                }) {
                    self.replace_url(url, cx);
                }
            } else {
                let now = cx.env.now_ms();
                with_storage(cx.env, |s| mark_boot_attempt(&r, s, now, load));
            }
        }
        // U23b: a restored tab the server doesn't hold rests on its
        // transcript (resuming it would spawn a CLI nobody asked for yet);
        // a held one resumes as before, and a `?prompt=` seed is an act.
        if let Some(r) = resume.clone()
            && restored
            && seed.as_deref().is_none_or(str::is_empty)
        {
            self.fetch(
                cx,
                "GET",
                "/api/sessions".into(),
                Vec::new(),
                None,
                Then::Life(LifeThen::LiveCheck {
                    resume: r,
                    at: resume_at,
                    seed,
                }),
            );
            return;
        }
        let opts = match resume {
            Some(r) => {
                let mut o = Map::new();
                o.insert("resume".into(), json!(r));
                if let Some(a) = resume_at {
                    o.insert("resumeSessionAt".into(), json!(a));
                }
                o
            }
            None => self.default_cwd_opts(),
        };
        self.create_session(opts, CreateBy::Boot { skipped, seed }, cx);
    }

    /// `defaultCwdRef.current ? { cwd } : {}`.
    fn default_cwd_opts(&self) -> Map<String, Value> {
        let mut o = Map::new();
        if let Some(cwd) = bound(&self.default_cwd) {
            o.insert("cwd".into(), json!(cwd));
        }
        o
    }

    /// `window.history.replaceState(…, "", url)`.
    fn replace_url(&mut self, url: String, cx: &mut Cx<'_>) {
        self.location = url.clone();
        cx.out.push(Effect::ReplaceUrl { url });
    }

    // ---------------------------------------------------------- transitions

    /// The hard cut both transitions start with: close the stream, unbind
    /// (so actions in the meantime fail soft) and clear the pane.
    fn cut_session(&mut self, cx: &mut Cx<'_>) {
        if let Some(es) = self.event_source.take() {
            self.close_stream(es, &mut cx.out);
        }
        self.session_id = None;
        self.reset_state();
    }

    /// `createSession(opts)`.
    fn create_session(&mut self, mut opts: Map<String, Value>, by: CreateBy, cx: &mut Cx<'_>) {
        self.switch_gen += 1;
        let seq = self.switch_gen;
        self.cut_session(cx);
        self.clear_resting();
        self.catching_up = truthy(opts.get("resume"));
        let resume = opts
            .get("resume")
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
            .map(str::to_owned);
        self.create_error = None;
        // A workspace chat names its workspace so the server doesn't fall
        // back to the shared cookie for the cwd (`4d2c5d62`).
        if !truthy(opts.get("cwd"))
            && !truthy(opts.get("workspaceId"))
            && let Some(ctx) = self.context.as_ref()
            && ctx.kind == ChatContextKind::Workspace
            && !ctx.id.is_empty()
        {
            opts.insert("workspaceId".into(), json!(ctx.id));
        }
        let body = claudius_core::js_string::stringify(&Value::Object(opts));
        self.fetch(
            cx,
            "POST",
            "/api/sessions".into(),
            vec![("Content-Type", "application/json")],
            Some(body),
            Then::Life(LifeThen::Create { seq, by, resume }),
        );
    }

    pub(crate) fn life_settled(&mut self, then: LifeThen, outcome: FetchOutcome, cx: &mut Cx<'_>) {
        match then {
            LifeThen::OpenTabs { at, seed } => {
                // `typeof data.activeId === "string" && data.activeId`; a
                // failure of any kind creates fresh.
                let active = outcome
                    .ok()
                    .then(|| outcome.json())
                    .flatten()
                    .and_then(|d| {
                        prop(Some(&d), "activeId")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .filter(|a| !a.is_empty());
                let restored = active.is_some();
                self.continue_boot(active, at, seed, restored, cx);
            }
            LifeThen::LiveCheck { resume, at, seed } => {
                // `rows.some((row) => row?.id === resume)`; a failure of any
                // kind can't tell, and rests (which spawns nothing).
                let held = outcome.ok()
                    && matches!(outcome.json(), Some(Value::Array(rows)) if rows.iter().any(|row| {
                        row.as_object()
                            .and_then(|o| o.get("id"))
                            .and_then(Value::as_str)
                            == Some(resume.as_str())
                    }));
                if self.unmounted {
                    return;
                }
                if !held {
                    self.rest_on(&resume, Value::Null, None, cx);
                    return;
                }
                let mut o = Map::new();
                o.insert("resume".into(), json!(resume));
                if let Some(a) = at {
                    o.insert("resumeSessionAt".into(), json!(a));
                }
                let by = CreateBy::Boot {
                    skipped: None,
                    seed,
                };
                self.create_session(o, by, cx);
            }
            LifeThen::Create { seq, by, resume } => {
                self.create_settled(seq, by, resume, &outcome, cx);
            }
            LifeThen::Transcript { seq, id, after } => {
                self.transcript_settled(seq, &id, after, &outcome, cx);
            }
            LifeThen::Switch { seq, id } => {
                // The id is already known (the stream route resumes the
                // session itself); the reply is read for two things. U23a: a
                // 409 means another Claudius process owns it, so rest on it
                // read-only. CC 2.1.354: an OK reply's `openElsewhere` (the
                // conversation is still open in another process), applied
                // once this switch is known to still be current.
                let owner = owner_of_409(&outcome);
                let elsewhere = if owner.is_none() && outcome.ok() {
                    // `res.json().catch(() => null)`.
                    OpenElsewhereInfo::parse(
                        outcome
                            .json()
                            .as_ref()
                            .and_then(|r| prop(Some(r), "openElsewhere")),
                    )
                } else {
                    None
                };
                if seq != self.switch_gen {
                    return;
                }
                if let Some(owner) = owner {
                    self.open_elsewhere = None;
                    self.rest_on(&id, owner, None, cx);
                    return;
                }
                self.open_elsewhere = elsewhere.map(|info| (id.clone(), info));
                self.bind(&id, false, cx);
                self.refresh_sessions(AfterRefresh::Nothing, cx);
            }
            LifeThen::Advisor { id } => {
                if !outcome.ok() || self.session_ref().as_deref() != Some(id.as_str()) {
                    return;
                }
                // `res.json().catch(() => null)`, then `if (!body) return`.
                let Some(body) = outcome.json().filter(claudius_agent::js::truthy) else {
                    return;
                };
                self.advisor_available = prop(Some(&body), "available").and_then(Value::as_bool);
                self.advisor_model = prop(Some(&body), "model")
                    .and_then(Value::as_str)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned);
            }
            LifeThen::Badges { goal, seq } => {
                // The effect's cleanup (`cancelled`) ran: another session.
                if self.committed.as_ref().map(|c| c.badges_gen) != Some(seq) || !outcome.ok() {
                    return;
                }
                let Some(Value::Array(incoming)) = outcome
                    .json()
                    .and_then(|d| prop(Some(&d), "uuids").cloned())
                else {
                    return;
                };
                let set = if goal {
                    &mut self.goal_uuids
                } else {
                    &mut self.suggested_uuids
                };
                for u in incoming {
                    if let Value::String(u) = u {
                        set.insert(u);
                    }
                }
            }
            LifeThen::SeedInput { session, text } => match outcome {
                FetchOutcome::Failed(error) => {
                    cx.out.push(Effect::UnhandledRejection { error });
                    if !self.unmounted {
                        cx.out.push(Effect::SeedLost { session, text });
                        return;
                    }
                    let since = cx.env.now_ms();
                    self.read_seed_draft(
                        PromptSeed {
                            text,
                            session,
                            since,
                        },
                        cx,
                    );
                }
                // The session is gone or can't take it: its draft keeps it.
                FetchOutcome::Response { .. } if !outcome.ok() => {
                    let since = cx.env.now_ms();
                    self.keep_seed(
                        PromptSeed {
                            text,
                            session,
                            since,
                        },
                        json!({}),
                        cx,
                    );
                }
                FetchOutcome::Response { .. } => {}
            },
            LifeThen::SeedDraft { seed } => {
                if matches!(outcome, FetchOutcome::Failed(_)) {
                    self.seed_draft_later(seed, cx);
                }
            }
            LifeThen::SeedDraftRead { seed } => match outcome {
                FetchOutcome::Failed(_) => self.seed_draft_later(seed, cx),
                FetchOutcome::Response { .. } if outcome.ok() => {
                    let draft = outcome.json().unwrap_or_default();
                    // An earlier try arrived after all.
                    if draft["text"] != seed.text.as_str() {
                        self.keep_seed(seed, draft, cx);
                    }
                }
                FetchOutcome::Response { .. } => {}
            },
        }
    }

    fn seed_draft_later(&mut self, seed: PromptSeed, cx: &mut Cx<'_>) {
        if cx.env.now_ms() - seed.since < SEED_KEEP_MS {
            self.prompt_seed = Some(seed);
            self.set_timer(&mut cx.out, TimerFn::SeedDraft, SEED_RETRY_MS, false);
        }
    }

    /// The session may have been opened again, and typed in, since the seed
    /// was lost: its draft is read first.
    pub(crate) fn read_seed_draft(&mut self, seed: PromptSeed, cx: &mut Cx<'_>) {
        self.fetch(
            cx,
            "GET",
            format!("/api/sessions/{}/prompt-draft", seed.session),
            vec![],
            None,
            Then::Life(LifeThen::SeedDraftRead { seed }),
        );
    }

    /// Keeps a seed that didn't arrive as its session's draft, after what
    /// `draft` holds.
    fn keep_seed(&mut self, seed: PromptSeed, draft: Value, cx: &mut Cx<'_>) {
        let mut body = json!({ "text": seed.text });
        if let Some(typed) = draft["text"].as_str().filter(|t| !t.is_empty()) {
            body["text"] = format!("{typed}\n\n{}", seed.text).into();
        }
        if let Some(images) = draft["images"].as_array().filter(|i| !i.is_empty()) {
            body["images"] = images.clone().into();
        }
        self.fetch(
            cx,
            "PUT",
            format!("/api/sessions/{}/prompt-draft", seed.session),
            vec![("Content-Type", "application/json")],
            Some(claudius_core::js_string::stringify(&body)),
            Then::Life(LifeThen::SeedDraft { seed }),
        );
    }

    /// `createSession`'s reply.
    fn create_settled(
        &mut self,
        seq: u64,
        by: CreateBy,
        resume: Option<String>,
        outcome: &FetchOutcome,
        cx: &mut Cx<'_>,
    ) {
        // U23a: another Claudius process owns the session being resumed:
        // show it read-only (its transcript) with "Take over", not an error.
        if let Some(resume) = resume
            && let Some(owner) = owner_of_409(outcome)
        {
            if seq != self.switch_gen {
                self.resolve_create(by, None, cx);
            } else {
                self.rest_on(&resume, owner, Some(by), cx);
            }
            return;
        }
        let reply = match outcome {
            FetchOutcome::Failed(_) => Err(session_start_connection_lost()),
            FetchOutcome::Response { status, .. } if !outcome.ok() => {
                Err(match http_error(*status, outcome.json().as_ref()) {
                    Ok(msg) => msg,
                    Err(thrown) => thrown.message,
                })
            }
            FetchOutcome::Response { body, .. } => match outcome.json() {
                None => {
                    let text = body.strip_prefix('\u{feff}').unwrap_or(body);
                    Err(claudius_agent::js::json_parse_error(text).unwrap_or_default())
                }
                Some(Value::Null) => Err(
                    "Cannot destructure property 'id' of '(intermediate value)' as it is null."
                        .to_owned(),
                ),
                Some(v) => Ok((
                    prop(Some(&v), "id").cloned(),
                    prop(Some(&v), "cwd").cloned(),
                    OpenElsewhereInfo::parse(prop(Some(&v), "openElsewhere")),
                )),
            },
        };
        if seq != self.switch_gen {
            // A newer create or switch superseded this one. The session was
            // made all the same, and the seed is its.
            if let CreateBy::Boot {
                seed: Some(seed), ..
            } = &by
                && let Ok((Some(Value::String(id)), ..)) = &reply
                && !id.is_empty()
            {
                self.send_seed(id.clone(), seed.clone(), &mut cx.out);
                cx.out.push(Effect::SeedElsewhere {
                    session: id.clone(),
                });
            }
            self.resolve_create(by, None, cx);
            return;
        }
        match reply {
            Ok((id, cwd, elsewhere)) => {
                // Deliberate: an id that isn't a string binds its JS string.
                let id = match id {
                    Some(Value::String(s)) => s,
                    Some(v) => to_js_string(&v).unwrap_or_default(),
                    None => "undefined".to_owned(),
                };
                // CC 2.1.354: the resumed conversation is still open in
                // another process (a fresh session never is).
                self.open_elsewhere = elsewhere.map(|info| (id.clone(), info));
                self.bind(&id, false, cx);
                if let Some(Value::String(c)) = cwd
                    && !c.is_empty()
                {
                    self.cwd = Value::String(c);
                }
                self.refresh_sessions(AfterRefresh::Created(Created { by, id }), cx);
            }
            Err(msg) => {
                self.catching_up = false;
                self.errors.push(json!(msg));
                self.create_error = Some(msg);
                self.resolve_create(by, None, cx);
            }
        }
    }

    /// `await refreshSessions(); return id`.
    pub(crate) fn created(&mut self, c: Created, cx: &mut Cx<'_>) {
        self.resolve_create(c.by, Some(c.id), cx);
    }

    /// `createSession` resolved with `created` (`null` as `None`).
    fn resolve_create(&mut self, by: CreateBy, created: Option<String>, cx: &mut Cx<'_>) {
        match by {
            CreateBy::NewSession => cx.out.push(Effect::ActionResolved {
                action: Action::CreateNewSession,
                outcome: created.map_or(Value::Null, Value::String),
            }),
            CreateBy::Quiet => {}
            CreateBy::Boot { skipped, seed } => self.boot_created(skipped, seed, created, cx),
            CreateBy::Wake(then) => {
                let id = created.filter(|c| !c.is_empty());
                self.woken(then, id, cx);
            }
        }
    }

    /// The boot after its create: pin a skipped boot's notice to the fresh
    /// session (or drop it with none), and start a `?prompt=` seed.
    fn boot_created(
        &mut self,
        skipped: Option<String>,
        seed: Option<String>,
        created: Option<String>,
        cx: &mut Cx<'_>,
    ) {
        let created = created.filter(|c| !c.is_empty());
        if let Some(skipped) = skipped
            && !self.unmounted
            && self.skipped_boot.as_ref().is_some_and(|p| p.id == skipped)
        {
            self.skipped_boot = created.clone().map(|fresh| SkippedBoot {
                id: skipped,
                fresh_id: Some(fresh),
            });
        }
        if let (Some(session), Some(text)) = (created, seed) {
            if self.unmounted {
                cx.out.push(Effect::SeedElsewhere {
                    session: session.clone(),
                });
                self.send_seed(session, text, &mut cx.out);
                return;
            }
            self.prompt_seed = Some(PromptSeed {
                text,
                session,
                since: cx.env.now_ms(),
            });
            self.prompt_seed_fired(true, cx);
        }
    }

    /// POSTs the `?prompt=` seed to the session its create made.
    fn send_seed(&mut self, session: String, text: String, out: &mut Vec<Effect>) {
        if session.is_empty() || text.is_empty() {
            return;
        }
        let body = claudius_core::js_string::stringify(&json!({ "text": text }));
        self.fetch_into(
            out,
            "POST",
            format!("/api/sessions/{session}/input"),
            vec![("Content-Type", "application/json")],
            Some(body),
            Then::Life(LifeThen::SeedInput { session, text }),
        );
    }

    /// Whether a `?prompt=` seed is still on its way (its create, its wait,
    /// its POST): an unmounted machine is kept until it isn't.
    pub fn owes_seed(&self) -> bool {
        let seeded =
            |by: &CreateBy| matches!(by, CreateBy::Boot { seed: Some(s), .. } if !s.is_empty());
        self.prompt_seed.is_some()
            || self.in_flight.values().any(|t| match t {
                Then::Life(LifeThen::Create { by, .. }) => seeded(by),
                Then::Life(
                    LifeThen::SeedInput { .. }
                    | LifeThen::SeedDraft { .. }
                    | LifeThen::SeedDraftRead { .. },
                ) => true,
                _ => false,
            })
            || self
                .refreshes
                .values()
                .any(|r| matches!(&r.then, AfterRefresh::Created(c) if seeded(&c.by)))
    }

    /// The `?prompt=` seed: wait (100 ms steps, up to 5 s) for a bound
    /// session, strip `?prompt=` from the URL, then from 600 ms on (every
    /// 250 ms while a turn runs) POST it to `/input` once idle.
    ///
    /// It goes to the session the boot's create made.
    pub(crate) fn prompt_seed_fired(&mut self, wait: bool, cx: &mut Cx<'_>) {
        let Some(seed) = self.prompt_seed.clone() else {
            return;
        };
        if wait {
            if bound(&self.session_id).is_none() && cx.env.now_ms() - seed.since < 5000.0 {
                self.set_timer(
                    &mut cx.out,
                    TimerFn::PromptSeed { wait: true },
                    100.0,
                    false,
                );
                return;
            }
            let href = self.location.clone();
            if let Some(url) = edit_query(&href, |q| delete(q, "prompt")) {
                self.replace_url(url, cx);
            }
            self.set_timer(
                &mut cx.out,
                TimerFn::PromptSeed { wait: false },
                600.0,
                false,
            );
        } else if self.pending && self.session_id.as_deref() == Some(seed.session.as_str()) {
            self.set_timer(
                &mut cx.out,
                TimerFn::PromptSeed { wait: false },
                250.0,
                false,
            );
        } else {
            self.prompt_seed = None;
            self.send_seed(seed.session, seed.text, &mut cx.out);
        }
    }

    // ---------------------------------------------------------- resting

    /// `takeOver`'s `createSession(opts)` (U23a), whose id nobody reads.
    /// No commit, as in [`Self::wake`]: it resumes the session shown.
    pub(crate) fn create_session_by(&mut self, opts: Map<String, Value>, cx: &mut Cx<'_>) {
        self.create_session(opts, CreateBy::Quiet, cx);
    }

    /// `clearResting()` (U23a/b): the chat no longer rests on a tab.
    pub(crate) fn clear_resting(&mut self) {
        self.resting_id = None;
        self.owned_elsewhere = Some(Value::Null);
    }

    /// `restOn(id, owner)` (U23b): show `id`'s transcript off disk with no
    /// stream and no CLI (a restored tab the server doesn't hold; U23a: a
    /// session another Claudius process owns, `owner` not `null`).
    /// `session_id` names the tab, `session_ref()` stays `None`, so an act
    /// wakes it instead of posting to it. `after`: the create that awaits
    /// it, resolved (with `null`) once the transcript is in.
    pub(crate) fn rest_on(
        &mut self,
        id: &str,
        owner: Value,
        after: Option<CreateBy>,
        cx: &mut Cx<'_>,
    ) {
        self.switch_gen += 1;
        let seq = self.switch_gen;
        self.cancel_stream_recovery(&mut cx.out);
        if let Some(es) = self.event_source.take() {
            self.close_stream(es, &mut cx.out);
        }
        self.session_id = None;
        self.reset_state();
        self.resting_id = Some(id.to_owned());
        self.owned_elsewhere = Some(owner);
        self.session_id = Some(id.to_owned());
        self.catching_up = true;
        self.create_error = None;
        let encoded =
            claudius_core::js_string::encode_uri_component(id).unwrap_or_else(|| id.to_owned());
        self.fetch(
            cx,
            "GET",
            format!("/api/sessions/transcript/{encoded}"),
            Vec::new(),
            None,
            Then::Life(LifeThen::Transcript {
                seq,
                id: id.to_owned(),
                after,
            }),
        );
    }

    /// `restOn`'s transcript read: its messages through the reducer as the
    /// stream's replay delivers them (`{ type: "sdk", message, at }`, `at`
    /// the message's own time or one past the last), then `replay_done`
    /// and `ready`, unless a newer transition started meanwhile. A reply
    /// that isn't a transcript rests on an empty pane.
    fn transcript_settled(
        &mut self,
        seq: u64,
        id: &str,
        after: Option<CreateBy>,
        outcome: &FetchOutcome,
        cx: &mut Cx<'_>,
    ) {
        let messages = match outcome.ok().then(|| outcome.json()).flatten() {
            Some(Value::Object(mut o)) => match o.remove("messages") {
                Some(Value::Array(list)) => list,
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        if seq == self.switch_gen {
            let mut carried: Option<i64> = None;
            let mut events = Vec::with_capacity(messages.len() + 2);
            for message in messages {
                let parsed = message
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(claudius_core::js_date::date_parse);
                let at = parsed.or(carried.map(|c| c + 1));
                if at.is_some() {
                    carried = at;
                }
                let mut ev = json!({ "type": "sdk", "message": message });
                if let Some(a) = at {
                    ev["at"] = json!(a);
                }
                events.push(ev);
            }
            events.push(json!({ "type": "replay_done", "hasMoreAbove": false }));
            events.push(json!({ "type": "ready", "sessionId": id }));
            for ev in events {
                // Deliberate: a message the reducer throws on is reported
                // as the stream reports one, and the rest still apply (the
                // TS would reject `restOn`; the server's transcript never
                // holds one).
                if let Err(error) = self.apply_event(ServerEvent::from_value(ev), cx) {
                    cx.out.push(Effect::BadPayload { error });
                }
            }
        }
        if let Some(by) = after {
            self.resolve_create(by, None, cx);
        }
    }

    /// `wake()` (U23b): resume the resting tab (one `--resume`) and bind,
    /// as a tab click does, then run `then` on it. `false` when nothing
    /// rests here, a session is bound, or the session is owned elsewhere
    /// (only "Take over" resumes that): `wake()` resolved `null` at once.
    pub(crate) fn wake(&mut self, then: WakeThen, cx: &mut Cx<'_>) -> bool {
        let Some(id) = self.resting_id.clone().filter(|r| !r.is_empty()) else {
            return false;
        };
        if self.session_ref().is_some() || truthy(self.owned_elsewhere.as_ref()) {
            return false;
        }
        let mut o = Map::new();
        o.insert("resume".into(), json!(id));
        // No commit here: the page renders once the act is over, so a
        // resume of the tab it showed doesn't re-run the per-session
        // effects (`sessionId` ends where it started).
        self.create_session(o, CreateBy::Wake(then), cx);
        true
    }

    /// The act a wake was for, on the woken session `id` (`None`: the
    /// resume failed or was superseded).
    fn woken(&mut self, then: WakeThen, id: Option<String>, cx: &mut Cx<'_>) {
        match (then, id) {
            (WakeThen::Send { text, images, opts }, Some(id)) => {
                self.send_to(id, &text, images.as_deref(), &opts, cx);
            }
            (WakeThen::Send { .. }, None) => cx.out.push(Effect::ActionResolved {
                action: Action::Send,
                outcome: json!({ "ok": false, "error": "no session" }),
            }),
            (WakeThen::Enqueue { text, images }, Some(id)) => {
                self.enqueue_to(id, &text, images.as_deref(), cx);
            }
            (WakeThen::Enqueue { .. }, None) => cx.out.push(Effect::ActionResolved {
                action: Action::Enqueue,
                outcome: json!({ "ok": false, "error": "no session" }),
            }),
            (WakeThen::PermissionMode(mode), Some(id)) => {
                self.set_permission_mode_to(id, &mode, cx);
            }
            (WakeThen::EnterPlan, Some(id)) => self.enter_plan_mode_on(id, cx),
            (WakeThen::EnterPlan, None) => cx.out.push(Effect::ActionResolved {
                action: Action::EnterPlan,
                outcome: json!({ "ok": false, "error": "no session" }),
            }),
            (WakeThen::Model { m, source }, Some(id)) => {
                self.set_model_to(id, m.as_deref(), source.as_deref(), cx);
            }
            (
                WakeThen::Effort {
                    level,
                    session_only,
                },
                Some(id),
            ) => self.set_effort_to(id, &level, session_only, cx),
            (_, None) => {}
        }
    }

    // ---------------------------------------------------------- commits

    /// The effects a render runs after an input changed what they watch
    /// (see the module docs). A no-op before `mount` and after `unmount`.
    pub(crate) fn commit(&mut self, cx: &mut Cx<'_>) {
        let Some(prev) = self.committed.clone() else {
            return;
        };
        let session_changed = prev.session_id != self.session_id;
        let route_changed =
            session_changed || prev.pathname != self.pathname || prev.resting_id != self.resting_id;
        let mut seq = prev.badges_gen;
        if session_changed {
            seq += 1;
            for goal in [false, true] {
                let (set, route) = if goal {
                    (&mut self.goal_uuids, "goal-messages")
                } else {
                    (&mut self.suggested_uuids, "suggested-messages")
                };
                set.clear();
                if let Some(id) = bound(&self.session_id) {
                    self.fetch(
                        cx,
                        "GET",
                        format!("/api/sessions/{id}/{route}"),
                        Vec::new(),
                        None,
                        Then::Life(LifeThen::Badges { goal, seq }),
                    );
                }
            }
        }
        if route_changed {
            if let Some(w) = self.url_write.take() {
                self.clear_timer(&mut cx.out, w.timer);
            }
            // U23b: a resting tab isn't bound: `?session=` would make a
            // reload resume it instead of resting on it again.
            if !self.is_pane()
                && !self.resting()
                && let (true, Some(id)) = (
                    self.pathname.as_deref().is_some_and(is_session_url_path),
                    bound(&self.session_id),
                )
            {
                let timer = self.set_timer(&mut cx.out, TimerFn::UrlWriter, 500.0, false);
                self.url_write = Some(UrlWrite {
                    timer,
                    session: id,
                    navigated: false,
                    intent_seq_at_start: (self.nav_intent_seq, cx.env.nav_intent_seq()),
                });
            }
        }
        if (session_changed || prev.replaying != self.replaying)
            && !self.replaying
            && let Some(id) = bound(&self.session_id)
        {
            with_storage(cx.env, |s| clear_boot_attempt_for(&id, s));
        }
        if self.skipped_boot.is_some()
            && scope_skipped_boot(self.skipped_boot.clone(), self.session_id.as_deref()).is_none()
        {
            self.skipped_boot = None;
        }
        self.committed = Some(Committed {
            session_id: self.session_id.clone(),
            pathname: self.pathname.clone(),
            resting_id: self.resting_id.clone(),
            replaying: self.replaying,
            badges_gen: seq,
        });
    }

    /// `resetState()`: the pane forgets the session it showed. The polled
    /// list, the stream health, the notices outside the session (nudges,
    /// the model-switch toast, `createError`, the skipped boot) and the once-per-id guards stay.
    pub(crate) fn reset_state(&mut self) {
        self.ready = false;
        self.transcript_path = None;
        self.pending = false;
        self.background_tasks = json!(0);
        self.holder_tab_id = Some(Value::Null);
        self.turn_started_at = None;
        self.last_turn_completed_at = None;
        self.observed_prompt_cache_ttl = None;
        self.prompt_cache_touched_at = None;
        self.prompt_cache_stream_start.clear();
        self.messages.clear();
        self.system_entries.clear();
        self.tool_progress = JsRecord::new();
        self.queue.clear();
        self.forget_answered(None);
        self.pending_permissions.clear();
        self.pending_asks.clear();
        self.pending_elicitations.clear();
        self.prompt_gone.clear();
        self.feedback_survey = None;
        self.opus_overload_nudge = None;
        self.api_retry = None;
        self.tips = Some(json!([]));
        self.spinner_verbs = Value::Null;
        self.session_recap = SessionRecap::idle();
        self.errors.clear();
        self.process_exited = false;
        self.slash_commands.clear();
        self.agents.clear();
        self.main_agent = Some(Value::Null);
        self.account = Some(Value::Null);
        self.skills.clear();
        self.cwd = Value::Null;
        self.agent_cwd = Some(Value::Null);
        self.cwd_markers.clear();
        self.usage = Value::Null;
        self.plan_usage = Value::Null;
        self.counted_usage = Default::default();
        self.last_rate_limit_info = None;
        self.seen_result_uuids = Default::default();
        self.tasks = JsRecord::new();
        self.live_background_task_ids = None;
        self.subagent_messages = JsRecord::new();
        self.pending_plan = Value::Null;
        self.fast_mode_state = Value::Null;
        self.fast_mode_disabled_reason = Value::Null;
        self.fast_mode_notice = Value::Null;
        self.chat_command_model_notice = Value::Null;
        self.auto_mode_off_notice = Value::Null;
        // Its button turns the advisor on in the session it names.
        self.advisor_disabled_notice = Value::Null;
        self.mode_change_refused_notice = Value::Null;
        self.prev_fast_mode_state = Value::Null;
        self.prompt_suggestions.clear();
        self.replaying = true;
        self.has_more_above = Some(Value::Bool(false));
        self.loading_older = false;
        self.latest_todos.clear();
        self.todos_auto_cleared = Value::Null;
        self.recent_edits.clear();
        self.background_bashes = JsRecord::new();
        self.scheduled_loops = JsRecord::new();
        self.applied_wakeup_stops.clear();
        self.tool_history.clear();
        self.session_title = Value::Null;
        self.goal = None;
        self.mode_is(Some(json!("default")));
        self.model = Value::Null;
        self.effort = json!("auto");
        self.applied_effort = None;
        self.effort_wait = NO_EFFORT_WAIT;
        self.effort_change_waits = false;
        self.ultracode = false;
        self.fast_mode = false;
        self.fast_awaiting_engine = false;
        self.advisor_model = None;
        self.advisor_available = None;
        self.scratch.clear();
        self.scope_message_id.clear();
        self.last_assistant_uuid.clear();
    }
}

/// `ownerOf409(res)` (U23a): the owner a 409 from `POST /api/sessions`
/// names (`{ error, owner: { pid, host, takenAt } }`), rebuilt in that key
/// order, or `None` when the reply isn't that answer.
fn owner_of_409(outcome: &FetchOutcome) -> Option<Value> {
    let FetchOutcome::Response { status: 409, .. } = outcome else {
        return None;
    };
    let body = outcome.json()?;
    let owner = body.as_object()?.get("owner")?.as_object()?;
    let (pid, host, taken_at) = (owner.get("pid")?, owner.get("host")?, owner.get("takenAt")?);
    (pid.is_number() && host.is_string() && taken_at.is_number())
        .then(|| json!({ "pid": pid, "host": host, "takenAt": taken_at }))
}

/// The `!res.ok` branch: `{ error, name }` off the body (a body that isn't
/// JSON keeps the status), then `sessionStartHttpError`. `Ok` is the
/// message; `Err` is what threw on the way (its message is shown instead).
fn http_error(status: u16, body: Option<&Value>) -> Result<String, JsThrow> {
    let mut detail = None;
    if let Some(err) = prop(body, "error").filter(|e| claudius_agent::js::truthy(e)) {
        detail = Some(
            match prop(body, "name").filter(|n| claudius_agent::js::truthy(n)) {
                Some(name) => {
                    Value::String(format!("{}: {}", to_js_string(name)?, to_js_string(err)?))
                }
                None => err.clone(),
            },
        );
    }
    session_start_http_error(status, detail.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FixedEnv;
    use crate::boot_guard::{BOOT_MARKER_KEY, TabStorage};
    use crate::effect::{FetchId, FetchRequest, ReadyState, StreamId, TimerId};

    const NOW: f64 = 1_000_000.0;

    fn fetches(fx: &[Effect]) -> Vec<FetchRequest> {
        fx.iter()
            .filter_map(|e| match e {
                Effect::Fetch(r) => Some(r.clone()),
                _ => None,
            })
            .collect()
    }

    fn ok(body: &str) -> FetchOutcome {
        FetchOutcome::Response {
            status: 200,
            body: body.into(),
        }
    }

    /// A mounted pane whose boot POST is in flight: its id.
    fn booting(href: &str, env: &mut FixedEnv) -> (ChatState, FetchId) {
        let mut s = ChatState::new("tab-1");
        let fx = s.mount(
            Mount {
                href,
                page_load: NOW - 5.0,
            },
            env,
        );
        let post = fetches(&fx).pop().unwrap();
        assert_eq!((post.method, post.url.as_str()), ("POST", "/api/sessions"));
        (s, post.id)
    }

    /// Settle every fetch in `fx` with `{}`-ish replies, recursively.
    fn settle_all(s: &mut ChatState, fx: Vec<Effect>, env: &mut FixedEnv) -> Vec<Effect> {
        let mut out = Vec::new();
        let mut queue = fx;
        while !queue.is_empty() {
            let mut next = Vec::new();
            for e in queue {
                if let Effect::Fetch(r) = &e {
                    next.extend(s.fetch_settled(r.id, ok("[]"), env));
                }
                out.push(e);
            }
            queue = next;
        }
        out
    }

    #[test]
    fn a_superseded_create_neither_binds_nor_reports_an_id() {
        let mut env = FixedEnv::new(NOW);
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        let first = fetches(&s.create_new_session(&mut env)).pop().unwrap();
        let second = fetches(&s.create_new_session(&mut env)).pop().unwrap();
        // The boot's and the first create's replies land after the second
        // create started: both are moot.
        assert!(
            s.fetch_settled(boot, ok(r#"{"id":"a"}"#), &mut env)
                .is_empty()
        );
        let fx = s.fetch_settled(first.id, FetchOutcome::Failed("x".into()), &mut env);
        assert_eq!(
            fx,
            vec![Effect::ActionResolved {
                action: Action::CreateNewSession,
                outcome: Value::Null
            }]
        );
        assert_eq!(s.session_id, None);
        assert!(s.errors.is_empty() && s.create_error.is_none());
        let fx = s.fetch_settled(second.id, ok(r#"{"id":"b"}"#), &mut env);
        assert_eq!(s.session_id.as_deref(), Some("b"));
        let fx = settle_all(&mut s, fx, &mut env);
        assert!(fx.contains(&Effect::ActionResolved {
            action: Action::CreateNewSession,
            outcome: json!("b"),
        }));
    }

    #[test]
    fn a_superseded_switch_doesnt_bind() {
        let mut env = FixedEnv::new(NOW);
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        let fx = s.fetch_settled(boot, ok("{}"), &mut env);
        settle_all(&mut s, fx, &mut env);
        let a = fetches(&s.switch_session("b", &mut env)).pop().unwrap();
        let b = fetches(&s.switch_session("c", &mut env)).pop().unwrap();
        assert!(s.fetch_settled(a.id, ok("{}"), &mut env).is_empty());
        assert_eq!(s.session_id, None);
        s.fetch_settled(b.id, FetchOutcome::Failed("x".into()), &mut env);
        assert_eq!(s.session_id.as_deref(), Some("c"));
        assert!(s.catching_up);
    }

    #[test]
    fn a_create_reply_without_a_string_id_binds_its_js_string() {
        for (body, id) in [
            (r#"{}"#, "undefined"),
            (r#"{"id":5}"#, "5"),
            ("[1]", "undefined"),
        ] {
            let mut env = FixedEnv::new(NOW);
            let (mut s, boot) = booting("http://x/?session=a", &mut env);
            let fx = s.fetch_settled(boot, ok(body), &mut env);
            assert_eq!(s.session_id.as_deref(), Some(id), "{body}");
            assert!(fx.iter().any(|e| matches!(e,
                Effect::OpenEventSource { url, .. } if url.starts_with(&format!("/api/sessions/{id}/stream")))));
        }
    }

    #[test]
    fn unmount_cleans_up_and_leaves_the_boot_inert() {
        let mut env = FixedEnv::new(NOW);
        let mut s = ChatState::new("tab-1");
        s.pathname = Some("/".into());
        let fx = s.mount(
            Mount {
                href: "http://x/",
                page_load: 0.0,
            },
            &mut env,
        );
        // The poll first, then the boot.
        assert_eq!(
            fx[0],
            Effect::SetTimer {
                id: TimerId(1),
                ms: 30_000.0,
                repeat: true
            }
        );
        let tabs = fetches(&fx[1..]).pop().unwrap();
        assert_eq!(tabs.url, "/api/sessions/open-tabs");
        let fx = s.unmount();
        assert_eq!(fx, vec![Effect::ClearTimer { id: TimerId(1) }]);
        // The lookup lands after the unmount: no create.
        assert!(s.fetch_settled(tabs.id, ok("{}"), &mut env).is_empty());

        // Mounted and bound, with a write, a retry and a badge armed.
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        s.pathname = Some("/".into());
        let fx = s.fetch_settled(boot, ok(r#"{"id":"a"}"#), &mut env);
        let fx = settle_all(&mut s, fx, &mut env);
        assert!(fx.contains(&Effect::SetTimer {
            id: TimerId(2),
            ms: 500.0,
            repeat: false
        }));
        let es = s.event_source.unwrap();
        s.event_source_error(es, ReadyState::Closed, &mut env);
        assert_eq!(
            s.unmount(),
            vec![
                Effect::ClearTimer { id: TimerId(2) },
                Effect::ClearTimer { id: TimerId(1) },
                Effect::CloseEventSource { id: es },
                Effect::ClearTimer { id: TimerId(4) },
                Effect::ClearTimer { id: TimerId(3) },
            ]
        );
        assert_eq!(s.armed_timers().count(), 0);
        // The stream's late callbacks and the tab's visibility do nothing.
        let replay_done = r#"{"type":"replay_done","hasMoreAbove":false}"#;
        assert!(s.event_source_open(es, &mut env).is_empty());
        assert!(s.event_source_message(es, replay_done, &mut env).is_empty());
        assert!(
            s.event_source_error(es, ReadyState::Closed, &mut env)
                .is_empty()
        );
        assert!(s.visibility_changed(false, &mut env).is_empty());
        assert!(s.replaying);
        // No more commit effects.
        s.session_id = Some("z".into());
        let mut cx = Cx::new(&mut env);
        s.commit(&mut cx);
        assert!(cx.out.is_empty());
    }

    #[test]
    fn a_prompt_seed_waits_for_a_bound_session() {
        let mut env = FixedEnv::new(NOW);
        let mut s = ChatState::new("tab-1");
        s.location = "http://x/?prompt=hi".into();
        s.prompt_seed = Some(PromptSeed {
            text: "hi".into(),
            session: "a".into(),
            since: NOW,
        });
        let mut cx = Cx::new(&mut env);
        s.prompt_seed_fired(true, &mut cx);
        let [Effect::SetTimer { id, ms, .. }] = cx.out.as_slice() else {
            panic!("{:?}", cx.out);
        };
        assert_eq!(*ms, 100.0);
        let id = *id;
        // Still unbound: wait again; bound: strip the URL, then 600 ms.
        let fx = s.timer_fired(id, &mut env);
        let [Effect::SetTimer { id, ms: 100.0, .. }] = fx.as_slice() else {
            panic!("{fx:?}");
        };
        s.session_id = Some("a".into());
        let fx = s.timer_fired(*id, &mut env);
        assert_eq!(
            fx[0],
            Effect::ReplaceUrl {
                url: "http://x/".into()
            }
        );
        let Effect::SetTimer { id, ms: 600.0, .. } = fx[1] else {
            panic!("{fx:?}");
        };
        s.pending = true;
        let fx = s.timer_fired(id, &mut env);
        let [Effect::SetTimer { id, ms: 250.0, .. }] = fx.as_slice() else {
            panic!("{fx:?}");
        };
        s.pending = false;
        let fx = s.timer_fired(*id, &mut env);
        let req = fetches(&fx).pop().unwrap();
        assert_eq!(req.url, "/api/sessions/a/input");
        assert_eq!(req.body.as_deref(), Some(r#"{"text":"hi"}"#));
        assert_eq!(s.prompt_seed, None);
        let fx = s.fetch_settled(
            req.id,
            FetchOutcome::Failed("TypeError: x".into()),
            &mut env,
        );
        assert_eq!(
            fx,
            vec![
                Effect::UnhandledRejection {
                    error: "TypeError: x".into()
                },
                Effect::SeedLost {
                    session: "a".into(),
                    text: "hi".into()
                }
            ]
        );

        // After 5 s of no session, it goes ahead anyway, to its own.
        let mut s = ChatState::new("tab-1");
        s.location = "http://x/?prompt=hi&a=1".into();
        s.prompt_seed = Some(PromptSeed {
            text: "hi".into(),
            session: "a".into(),
            since: NOW - 5000.0,
        });
        let mut cx = Cx::new(&mut env);
        s.prompt_seed_fired(true, &mut cx);
        assert_eq!(
            cx.out[0],
            Effect::ReplaceUrl {
                url: "http://x/?a=1".into()
            }
        );
        let Effect::SetTimer { id, .. } = cx.out[1] else {
            panic!();
        };
        let req = fetches(&s.timer_fired(id, &mut env)).pop().unwrap();
        assert_eq!(req.url, "/api/sessions/a/input");
    }

    /// The seed's POSTs among `fx`.
    fn seed_posts(fx: &[Effect]) -> Vec<(FetchId, String)> {
        fetches(fx)
            .into_iter()
            .filter(|r| r.method == "POST" && r.url.ends_with("/input"))
            .map(|r| (r.id, r.url.clone()))
            .collect()
    }

    /// GF317: the seed goes to the session its own create made, once,
    /// whatever the chat moved to meanwhile; refused, it is that session's
    /// draft.
    #[test]
    fn a_prompt_seed_goes_only_to_its_own_session() {
        let made = r#"{"id":"mine"}"#;
        let to_mine = "/api/sessions/mine/input".to_owned();
        // Moved to B (or the page left) while the create was out.
        for leave in [false, true] {
            let mut env = FixedEnv::new(NOW);
            let (mut s, boot) = booting("http://x/?new=1&prompt=hi", &mut env);
            assert!(s.owes_seed());
            let fx = if leave {
                s.unmount()
            } else {
                s.switch_session("b", &mut env)
            };
            assert_eq!(seed_posts(&fx), [], "leave: {leave}");
            let fx = s.fetch_settled(boot, ok(made), &mut env);
            let sent = seed_posts(&fx);
            assert_eq!(sent.len(), 1, "leave: {leave}");
            assert_eq!(sent[0].1, to_mine);
            assert!(s.owes_seed());
            s.fetch_settled(sent[0].0, ok("{}"), &mut env);
            assert!(!s.owes_seed());
            assert_ne!(s.session_id.as_deref(), Some("mine"));
        }
        // Moved while it waited.
        for leave in [false, true] {
            let mut env = FixedEnv::new(NOW);
            let (mut s, boot) = booting("http://x/?new=1&prompt=hi", &mut env);
            let fx = s.fetch_settled(boot, ok(made), &mut env);
            settle_all(&mut s, fx, &mut env);
            assert_eq!(s.prompt_seed.as_ref().unwrap().session, "mine");
            let fx = if leave {
                s.unmount()
            } else {
                let fx = s.switch_session("b", &mut env);
                assert_eq!(seed_posts(&fx), []);
                settle_all(&mut s, fx, &mut env);
                assert_eq!(s.session_id.as_deref(), Some("b"));
                // B's own turn doesn't hold it back.
                s.pending = true;
                let wait = s
                    .armed_timers()
                    .find(|(_, f)| matches!(f, TimerFn::PromptSeed { .. }))
                    .map(|(id, _)| id)
                    .unwrap();
                s.timer_fired(wait, &mut env)
            };
            let sent = seed_posts(&fx);
            assert_eq!(sent.len(), 1, "leave: {leave}");
            assert_eq!(sent[0].1, to_mine);
            // Refused: kept as its draft.
            let gone = FetchOutcome::Response {
                status: 404,
                body: "{}".into(),
            };
            let fx = s.fetch_settled(sent[0].0, gone, &mut env);
            let draft = fetches(&fx).pop().unwrap();
            assert_eq!(
                (draft.method, draft.url.as_str(), draft.body.as_deref()),
                (
                    "PUT",
                    "/api/sessions/mine/prompt-draft",
                    Some(r#"{"text":"hi"}"#)
                )
            );
            assert!(s.owes_seed());
            s.fetch_settled(draft.id, ok("{}"), &mut env);
            assert!(!s.owes_seed());
        }
    }

    /// GF518: a seed whose POST gets no reply goes to the page, for the
    /// message box; with no page left, to the draft, until the server answers.
    #[test]
    fn a_prompt_seed_with_no_reply_is_kept() {
        let lost = || FetchOutcome::Failed("TypeError: Failed to fetch".into());
        for leave in [false, true] {
            let mut env = FixedEnv::new(NOW);
            let (mut s, boot) = booting("http://x/?new=1&prompt=hi", &mut env);
            let fx = if leave {
                s.unmount();
                s.fetch_settled(boot, ok(r#"{"id":"mine"}"#), &mut env)
            } else {
                let fx = s.fetch_settled(boot, ok(r#"{"id":"mine"}"#), &mut env);
                settle_all(&mut s, fx, &mut env);
                s.prompt_seed = None;
                let mut out = Vec::new();
                s.send_seed("mine".into(), "hi".into(), &mut out);
                out
            };
            let sent = seed_posts(&fx)[0].0;
            let fx = s.fetch_settled(sent, lost(), &mut env);
            let to_box = Effect::SeedLost {
                session: "mine".into(),
                text: "hi".into(),
            };
            assert_eq!(fx.contains(&to_box), !leave);
            assert_eq!(s.owes_seed(), leave);
            if !leave {
                continue;
            }
            let mut fx = fx;
            // The server is away twice; by then something was typed there.
            let typed = r#"{"text":"typed","images":[]}"#;
            let put = r#"{"text":"typed\n\nhi"}"#;
            for (method, body, answer) in [
                ("GET", None, lost()),
                ("GET", None, ok(typed)),
                ("PUT", Some(put), lost()),
                ("GET", None, ok(typed)),
                ("PUT", Some(put), ok("{}")),
            ] {
                let draft = fetches(&fx).pop().unwrap();
                assert_eq!(
                    (draft.method, draft.url.as_str(), draft.body.as_deref()),
                    (method, "/api/sessions/mine/prompt-draft", body)
                );
                fx = s.fetch_settled(draft.id, answer, &mut env);
                let next = s.armed_timers().find(|(_, f)| *f == TimerFn::SeedDraft);
                if let Some((id, _)) = next {
                    assert!(s.owes_seed());
                    fx = s.timer_fired(id, &mut env);
                }
            }
            assert!(!s.owes_seed());
        }
    }

    /// An env whose page can't use `sessionStorage`.
    struct NoStorageEnv(FixedEnv);
    impl ClientEnv for NoStorageEnv {
        fn now_ms(&mut self) -> f64 {
            self.0.now_ms()
        }
        fn random_uuid(&mut self) -> String {
            self.0.random_uuid()
        }
    }

    /// GF176: waking a resting tab, or making a new session from it, isn't
    /// a page boot: the guard's marker is neither read nor written, and
    /// each makes one create.
    #[test]
    fn waking_a_resting_tab_leaves_the_guard_alone() {
        let old = json!({"id": "a", "at": NOW - 10.0, "load": 1.0}).to_string();
        for marker in [None, Some(old)] {
            for (woken, href, body) in [
                (Woken::Resume, "http://x/?session=a", r#"{"resume":"a"}"#),
                (Woken::New, "http://x/?new=1", "{}"),
                (
                    Woken::Draft("hi".into()),
                    "http://x/?new=1",
                    r#"{"initialDraftText":"hi"}"#,
                ),
                (Woken::At("/w".into()), "http://x/?new=1", r#"{"cwd":"/w"}"#),
            ] {
                let mut env = FixedEnv::new(NOW);
                if let Some(m) = &marker {
                    let storage = env.session_storage().expect("a storage");
                    storage.set_item(BOOT_MARKER_KEY, m).unwrap();
                }
                let mut s = ChatState::new("tab-1");
                let page_load = 2.0;
                let fx = s.mount_woken(Mount { href, page_load }, woken.clone(), &mut env);
                let made = fetches(&fx);
                assert_eq!(made.len(), 1, "{woken:?}");
                assert_eq!(made[0].body.as_deref(), Some(body), "{woken:?}");
                assert_eq!(s.skipped_boot_session(), None);
                let storage = env.session_storage().expect("a storage");
                assert_eq!(storage.get_item(BOOT_MARKER_KEY).unwrap(), marker);
            }
        }
    }

    #[test]
    fn without_storage_the_guard_never_skips() {
        let mut env = NoStorageEnv(FixedEnv::new(NOW));
        let mut s = ChatState::new("tab-1");
        let fx = s.mount(
            Mount {
                href: "http://x/?session=a",
                page_load: 1.0,
            },
            &mut env,
        );
        let post = fetches(&fx).pop().unwrap();
        assert_eq!(post.body.as_deref(), Some(r#"{"resume":"a"}"#));
        assert_eq!(s.skipped_boot, None);
        assert!(s.open_skipped_boot_session(&mut env).is_empty());
    }

    #[test]
    fn the_guard_skips_and_open_anyway_forces_it() {
        let mut env = FixedEnv::new(NOW);
        let marker = json!({ "id": "a", "at": NOW - 10.0, "load": 7.0 }).to_string();
        env.storage.set_item(BOOT_MARKER_KEY, &marker).unwrap();
        let (mut s, boot) = booting("http://x/p?session=a&at=u&session=b&new=0#h", &mut env);
        assert_eq!(s.location, "http://x/p?new=0#h");
        assert_eq!(s.skipped_boot_session().as_deref(), Some("a"));
        let fx = s.fetch_settled(boot, ok(r#"{"id":"f"}"#), &mut env);
        settle_all(&mut s, fx, &mut env);
        assert_eq!(
            s.skipped_boot,
            Some(SkippedBoot {
                id: "a".into(),
                fresh_id: Some("f".into())
            })
        );
        s.location = "http://x/p?session=f&new=1&session=g".into();
        assert_eq!(
            s.open_skipped_boot_session(&mut env),
            vec![Effect::AssignUrl {
                url: "http://x/p?session=a".into()
            }]
        );
        assert_eq!(
            env.storage.get_item(BOOT_FORCE_KEY).unwrap().as_deref(),
            Some("a")
        );
    }

    #[test]
    fn badge_and_advisor_replies_for_a_session_left_behind_are_dropped() {
        let mut env = FixedEnv::new(NOW);
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        let fx = s.fetch_settled(boot, ok(r#"{"id":"a"}"#), &mut env);
        let reqs = fetches(&fx);
        let by = |route: &str| reqs.iter().find(|r| r.url.ends_with(route)).unwrap().id;
        let (advisor, suggested, goal) = (
            by("/advisor"),
            by("/suggested-messages"),
            by("/goal-messages"),
        );
        s.switch_session("b", &mut env);
        s.fetch_settled(advisor, ok(r#"{"model":"m"}"#), &mut env);
        s.fetch_settled(suggested, ok(r#"{"uuids":["u"]}"#), &mut env);
        s.fetch_settled(goal, ok(r#"{"uuids":["g"]}"#), &mut env);
        assert_eq!(s.advisor_model, None);
        assert!(s.suggested_uuids.is_empty() && s.goal_uuids.is_empty());
    }

    #[test]
    fn chat_roots_and_query_edits() {
        for (p, root) in [
            ("/", true),
            ("/wks_0af", true),
            ("/wks_0af/", true),
            ("/wks_", false),
            ("/wks_0AF", false),
            ("/wks_0ag", false),
            ("/customize/cust_g/chat", false),
            ("/wks_0af//", false),
            ("/wks_0af/git", false),
            ("/customize/cust_9/chat", true),
            ("/customize/cust_9/chat/", true),
            ("/wks_0af/chat", true),
            ("/wks_0af/chat/", true),
            ("/customize/cust_9/chat/window", true),
            ("/customize/cust_9/chat/window/", true),
            ("/customize/cust_/chat", false),
            ("/customize/cust_9/chats", false),
            ("", false),
            ("/settings", false),
        ] {
            assert_eq!(is_session_url_path(p), root, "{p}");
        }
        assert_eq!(
            edit_query("http://x/?a=1", |q| delete(q, "a")).as_deref(),
            Some("http://x/")
        );
        assert_eq!(edit_query("not a url", |_| {}), None);
        let mut q = vec![
            ("s".into(), "1".into()),
            ("t".into(), "2".into()),
            ("s".into(), "3".into()),
        ];
        set(&mut q, "s", "9");
        assert_eq!(
            q,
            vec![("s".to_owned(), "9".to_owned()), ("t".into(), "2".into())]
        );
        set(&mut q, "u", "a b");
        assert_eq!(q.last().unwrap(), &("u".to_owned(), "a b".to_owned()));
        assert_eq!(param("http://x/?a=&a=2", "a"), None);
        assert_eq!(param("http://x/?a=x+y", "a").as_deref(), Some("x y"));
    }

    #[test]
    fn a_stream_the_machine_never_opened_is_ignored() {
        let mut env = FixedEnv::new(NOW);
        let mut s = ChatState::new("tab-1");
        s.session_id = Some("a".into());
        let ghost = StreamId(9);
        assert!(s.event_source_open(ghost, &mut env).is_empty());
        assert!(s.event_source_message(ghost, "{}", &mut env).is_empty());
        assert!(
            s.event_source_error(ghost, ReadyState::Closed, &mut env)
                .is_empty()
        );
        assert_eq!(s.stream_down_since, None);
    }

    /// A mounted pane bound to `id` (every fetch answered with `[]`).
    fn bound_pane(href: &str, id: &str, env: &mut FixedEnv) -> ChatState {
        let (mut s, boot) = booting(href, env);
        let fx = s.fetch_settled(boot, ok(&json!({ "id": id }).to_string()), env);
        settle_all(&mut s, fx, env);
        assert_eq!(s.session_id.as_deref(), Some(id));
        s
    }

    fn opened(fx: &[Effect]) -> Vec<StreamId> {
        fx.iter()
            .filter_map(|e| match e {
                Effect::OpenEventSource { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_create_in_flight_at_unmount_is_moot() {
        let mut env = FixedEnv::new(NOW);
        let marker = json!({ "id": "a", "at": NOW - 10.0, "load": 7.0 }).to_string();
        env.storage.set_item(BOOT_MARKER_KEY, &marker).unwrap();
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        let notice = s.skipped_boot.clone();
        assert!(notice.is_some());
        s.unmount();
        assert!(
            s.fetch_settled(boot, ok(r#"{"id":"f"}"#), &mut env)
                .is_empty()
        );
        assert_eq!(s.session_id, None);
        // The cleaned-up boot leaves the notice alone.
        assert_eq!(s.skipped_boot, notice);
    }

    #[test]
    fn a_skipped_boot_pins_only_its_own_truthy_session() {
        let marker = json!({ "id": "a", "at": NOW - 10.0, "load": 7.0 }).to_string();
        // A `""` id is no session: the notice goes.
        let mut env = FixedEnv::new(NOW);
        env.storage.set_item(BOOT_MARKER_KEY, &marker).unwrap();
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        let fx = s.fetch_settled(boot, ok(r#"{"id":""}"#), &mut env);
        settle_all(&mut s, fx, &mut env);
        assert_eq!(s.session_id.as_deref(), Some(""));
        assert_eq!(s.skipped_boot, None);
        // A notice that isn't this boot's is left as it is.
        let mut env = FixedEnv::new(NOW);
        env.storage.set_item(BOOT_MARKER_KEY, &marker).unwrap();
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        let other = SkippedBoot {
            id: "o".into(),
            fresh_id: None,
        };
        s.skipped_boot = Some(other.clone());
        let fx = s.fetch_settled(boot, ok(r#"{"id":"f"}"#), &mut env);
        settle_all(&mut s, fx, &mut env);
        assert_eq!(s.skipped_boot, Some(other));
    }

    #[test]
    fn a_failed_resume_stops_catching_up() {
        let mut env = FixedEnv::new(NOW);
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        assert!(s.catching_up);
        s.fetch_settled(boot, FetchOutcome::Failed("TypeError: x".into()), &mut env);
        assert!(!s.catching_up);
        assert_eq!(s.create_error, Some(session_start_connection_lost()));
        assert_eq!(s.errors, vec![json!(session_start_connection_lost())]);
    }

    #[test]
    fn a_bom_reply_that_isnt_json_reports_the_text_without_it() {
        let mut env = FixedEnv::new(NOW);
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        s.fetch_settled(boot, ok("\u{feff}oops"), &mut env);
        let want = claudius_agent::js::json_parse_error("oops").unwrap();
        assert!(!want.contains('\u{feff}'));
        assert_eq!(s.create_error, Some(want));
    }

    #[test]
    fn http_error_details() {
        let cases = [
            (
                json!({ "error": 0 }),
                "create session failed: server error (500)",
            ),
            (
                json!({ "error": "boom", "name": "" }),
                "create session failed: server error (500) \u{2014} boom",
            ),
            (
                json!({ "error": "boom", "name": "Error" }),
                "create session failed: server error (500) \u{2014} Error: boom",
            ),
            (
                json!({ "error": " \n" }),
                "create session failed: server error (500)",
            ),
        ];
        for (body, want) in cases {
            assert_eq!(http_error(500, Some(&body)).unwrap(), want, "{body}");
        }
        assert_eq!(
            http_error(404, Some(&json!({ "error": "gone" }))).unwrap(),
            "create session failed: gone"
        );
        assert_eq!(http_error(404, None).unwrap(), "create session failed: 404");
        let thrown = http_error(500, Some(&json!({ "error": 5 }))).unwrap_err();
        assert_eq!(thrown.message, "detail?.trim is not a function");
    }

    #[test]
    fn an_open_tabs_failure_creates_fresh() {
        let mut env = FixedEnv::new(NOW);
        let mut s = ChatState::new("tab-1");
        let fx = s.mount(
            Mount {
                href: "http://x/",
                page_load: 1.0,
            },
            &mut env,
        );
        let tabs = fetches(&fx).pop().unwrap();
        let reply = FetchOutcome::Response {
            status: 500,
            body: r#"{"activeId":"a"}"#.into(),
        };
        let post = fetches(&s.fetch_settled(tabs.id, reply, &mut env))
            .pop()
            .unwrap();
        assert_eq!(post.body.as_deref(), Some("{}"));
    }

    #[test]
    fn the_server_says_whether_the_advisor_is_offered() {
        use claudius_core::advisor;
        let mut env = FixedEnv::new(NOW);
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        let fx = s.fetch_settled(boot, ok(r#"{"id":"a"}"#), &mut env);
        let read = |fx: &[Effect]| {
            fetches(fx)
                .into_iter()
                .find(|r| r.url.ends_with("/advisor"))
                .unwrap()
                .id
        };
        assert!(s.advisor_offered());
        // Until it answers, the date decides.
        advisor::fix_clock(Some(advisor::OFF_AT_MS));
        assert!(!s.advisor_offered());
        s.fetch_settled(read(&fx), ok(r#"{"model":"m","available":true}"#), &mut env);
        assert!(s.advisor_offered());
        // Another session: its own server's answer, whatever the date here.
        let wake = fetches(&s.switch_session("b", &mut env)).pop().unwrap();
        assert!(!s.advisor_offered());
        advisor::fix_clock(None);
        let fx = s.fetch_settled(wake.id, ok("{}"), &mut env);
        s.fetch_settled(
            read(&fx),
            ok(r#"{"model":null,"available":false}"#),
            &mut env,
        );
        assert!(!s.advisor_offered());
        assert_eq!(s.advisor_model, None);
    }

    #[test]
    fn the_advisor_seed_keeps_the_model_on_a_falsy_body() {
        let mut env = FixedEnv::new(NOW);
        let (mut s, boot) = booting("http://x/?session=a", &mut env);
        let fx = s.fetch_settled(boot, ok(r#"{"id":"a"}"#), &mut env);
        let advisor = fetches(&fx)
            .into_iter()
            .find(|r| r.url.ends_with("/advisor"))
            .unwrap();
        s.advisor_model = Some("from-init".into());
        s.fetch_settled(advisor.id, ok("null"), &mut env);
        assert_eq!(s.advisor_model.as_deref(), Some("from-init"));
        // A switch's advisor read, with an empty model: none.
        let wake = fetches(&s.switch_session("b", &mut env)).pop().unwrap();
        let fx = s.fetch_settled(wake.id, ok("{}"), &mut env);
        let advisor = fetches(&fx)
            .into_iter()
            .find(|r| r.url.ends_with("/advisor"))
            .unwrap();
        s.advisor_model = Some("from-init".into());
        s.fetch_settled(advisor.id, ok(r#"{"model":""}"#), &mut env);
        assert_eq!(s.advisor_model, None);
    }

    #[test]
    fn a_switched_stream_doesnt_rebuild_on_open() {
        let mut env = FixedEnv::new(NOW);
        let mut s = bound_pane("http://x/?session=a", "a", &mut env);
        let wake = fetches(&s.switch_session("b", &mut env)).pop().unwrap();
        let fx = s.fetch_settled(wake.id, ok("{}"), &mut env);
        let [es] = opened(&fx)[..] else {
            panic!("{fx:?}")
        };
        let advisor = fetches(&fx)
            .into_iter()
            .find(|r| r.url.ends_with("/advisor"))
            .unwrap();
        s.fetch_settled(advisor.id, ok(r#"{"model":"m"}"#), &mut env);
        s.event_source_open(es, &mut env);
        assert_eq!(s.advisor_model.as_deref(), Some("m"));
        assert_eq!(s.stream_status, "live");
    }

    #[test]
    fn replay_done_clears_the_boot_marker_in_its_own_commit() {
        let mut env = FixedEnv::new(NOW);
        let mut s = bound_pane("http://x/?session=a", "a", &mut env);
        assert!(env.storage.get_item(BOOT_MARKER_KEY).unwrap().is_some());
        let es = s.event_source.unwrap();
        s.event_source_open(es, &mut env);
        let done = r#"{"type":"replay_done","hasMoreAbove":false}"#;
        s.event_source_message(es, done, &mut env);
        assert_eq!(env.storage.get_item(BOOT_MARKER_KEY).unwrap(), None);
    }

    #[test]
    fn stream_callbacks_of_a_session_left_behind_are_ignored() {
        let mut env = FixedEnv::new(NOW);
        let mut s = bound_pane("http://x/?session=a", "a", &mut env);
        let old = s.event_source.unwrap();
        let wake = fetches(&s.switch_session("b", &mut env)).pop().unwrap();
        s.fetch_settled(wake.id, ok("{}"), &mut env);
        s.stream_status = "connecting";
        s.stream_down_since = Some(1.0);
        s.reconnect_attempts = 3;
        assert!(s.event_source_open(old, &mut env).is_empty());
        assert!(
            s.event_source_error(old, ReadyState::Closed, &mut env)
                .is_empty()
        );
        let done = r#"{"type":"replay_done","hasMoreAbove":false}"#;
        assert!(s.event_source_message(old, done, &mut env).is_empty());
        assert_eq!(
            (
                s.stream_status,
                s.stream_down_since,
                s.reconnect_attempts,
                s.replaying
            ),
            ("connecting", Some(1.0), 3, true)
        );
        assert_eq!(s.reconnect_timer, None);
    }

    #[test]
    fn a_dead_stream_retries_once_at_a_time_and_not_after_a_switch() {
        let mut env = FixedEnv::new(NOW);
        let mut s = bound_pane("http://x/?session=a", "a", &mut env);
        let es = s.event_source.unwrap();
        let fx = s.event_source_error(es, ReadyState::Closed, &mut env);
        let retry = s.reconnect_timer.unwrap();
        assert!(fx.contains(&Effect::SetTimer {
            id: retry,
            ms: 1000.0,
            repeat: false
        }));
        // A second report of the same failure arms nothing more.
        let fx = s.event_source_error(es, ReadyState::Closed, &mut env);
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::SetTimer { .. })),
            "{fx:?}"
        );
        assert_eq!((s.reconnect_timer, s.reconnect_attempts), (Some(retry), 1));
        // The retry falls due while a switch is in flight: no rebind.
        s.switch_session("b", &mut env);
        let fx = s.timer_fired(retry, &mut env);
        assert!(opened(&fx).is_empty(), "{fx:?}");
        assert_eq!(s.session_id, None);
    }

    #[test]
    fn visibility_rebinds_a_bound_session_without_a_live_stream() {
        let mut env = FixedEnv::new(NOW);
        // A dead stream: rebound with the backoff reset.
        let mut s = bound_pane("http://x/?session=a", "a", &mut env);
        let es = s.event_source.unwrap();
        s.event_source_error(es, ReadyState::Closed, &mut env);
        assert_eq!(s.reconnect_attempts, 1);
        let fx = s.visibility_changed(false, &mut env);
        let [fresh] = opened(&fx)[..] else {
            panic!("{fx:?}")
        };
        assert_eq!(s.reconnect_timer, None);
        let fx = s.event_source_error(fresh, ReadyState::Closed, &mut env);
        let retry = s.reconnect_timer.unwrap();
        assert!(fx.contains(&Effect::SetTimer {
            id: retry,
            ms: 1000.0,
            repeat: false
        }));
        // No stream at all.
        let mut s = ChatState::new("tab-1");
        s.session_id = Some("a".into());
        let fx = s.visibility_changed(false, &mut env);
        assert_eq!(opened(&fx).len(), 1, "{fx:?}");
        // `""` is unbound: nothing to revive.
        let mut s = ChatState::new("tab-1");
        s.session_id = Some(String::new());
        let fx = s.visibility_changed(false, &mut env);
        assert!(opened(&fx).is_empty(), "{fx:?}");
        // Hidden: nothing at all.
        let mut s = ChatState::new("tab-1");
        s.session_id = Some("a".into());
        assert!(s.visibility_changed(true, &mut env).is_empty());
        assert!(s.hidden);
    }

    /// The snapshot keys the recorded events touch that `resetState`
    /// leaves alone (checked against the TS: none of them is in its list).
    const KEPT_BY_RESET: &[&str] = &[
        "runningHook",
        "longContextCreditsNudge",
        "authFailedNudge",
        "tokenExpiringNudge",
        "todosStale",
        "sdkQueuedTurns",
    ];

    #[test]
    fn a_cut_forgets_the_session_it_showed() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/client_session_golden.json"
        ))
        .unwrap();
        let fixture = claudius_core::js_string::parse(&text).unwrap();
        let mut env = FixedEnv::new(NOW);
        let mut dirty = bound_pane("http://x/?session=sess-1", "sess-1", &mut env);
        let mut clean = dirty.clone();
        let mut env2 = env.clone();
        let mut n = 0;
        for sc in fixture["scenarios"].as_array().unwrap() {
            if sc["name"].as_str().unwrap().starts_with("life-") {
                continue;
            }
            for step in sc["steps"].as_array().unwrap() {
                if let Some(data) = step["data"].as_str() {
                    dirty.on_message(data, &mut env);
                    n += 1;
                }
            }
        }
        assert!(n > 1000, "{n}");
        assert_ne!(dirty.snapshot(), clean.snapshot());
        dirty.switch_session("b", &mut env);
        clean.switch_session("b", &mut env2);
        let (got, want) = (dirty.snapshot(), clean.snapshot());
        let differ: Vec<&String> = want
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, v)| got[k.as_str()] != **v)
            .map(|(k, _)| k)
            .collect();
        assert_eq!(differ, KEPT_BY_RESET, "kept by the reset");
    }
}
