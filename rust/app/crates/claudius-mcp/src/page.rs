//! [`McpPage`]: `app/[workspaceId]/mcp/page.tsx` and its `useMcp` hook as
//! a model without GPUI. Each action returns the [`Out`]s to carry out
//! (the requests, the delayed refreshes, a navigation); each reply comes
//! back through its `*_settled` method.
//!
//! The hook's effects, as the page runs them:
//! - mounting reads the live sessions (`GET /api/sessions`) and the list
//!   (`GET /api/mcp?cwd=`) at once; a session in this workspace re-reads
//!   the list with its id, the earlier read dropped (the effect's abort);
//! - Refresh re-reads the list, showing "loading…" until it answers;
//! - a save that answers ok refreshes and closes the form; one that
//!   doesn't shows its error in the form, which stays open with Save
//!   enabled again; a remove that answers ok refreshes, a refused one shows
//!   its error on the row;
//! - Reconnect (ok) refreshes 800 ms later, Enable / Disable (ok) 500 ms
//!   later, "Reconnect all" 800 ms after every retry settled, whatever
//!   they answered;
//! - a new root under the page (the workspace's `rootPath` moved,
//!   U21p6i4) keeps the rows' open state, the form and its fields, the
//!   confirm and "Reconnecting…", and runs the `[cwd]` effects again, with
//!   no "loading…": the session lookup (page.tsx:67-87, an earlier one
//!   dropped) and the list (`useMcp`'s `[cwd, sessionId, refetchTrigger]`,
//!   useMcp.ts:58-91), with the session it has until the lookup finds
//!   another, the read in flight dropped (its abort).

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::form::{AddForm, Texts, Transport};
use crate::types::{
    self, LiveStatus, McpConfigFileError, McpList, ReconnectAttempt, ReconnectOutcome, Row, Scope,
};

/// What the page asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/sessions`, answered through [`McpPage::sessions_settled`].
    Sessions { generation: u64 },
    /// `GET /api/mcp?cwd=&sessionId=`, answered through
    /// [`McpPage::list_settled`].
    List {
        generation: u64,
        cwd: String,
        session: Option<String>,
    },
    /// `POST /api/mcp {scope, cwd, name, config}`, answered through
    /// [`McpPage::upsert_settled`].
    Upsert {
        form: u64,
        scope: Scope,
        cwd: String,
        name: String,
        config: Value,
    },
    /// `DELETE /api/mcp/<name>?scope=&cwd=`, answered through
    /// [`McpPage::remove_settled`].
    Remove {
        scope: String,
        cwd: String,
        name: String,
    },
    /// `POST /api/mcp/<name>/reconnect?sessionId=`, answered through
    /// [`McpPage::reconnect_settled`].
    Reconnect { name: String, session: String },
    /// One reconnect per name, all at once; [`McpPage::reconnect_all_settled`]
    /// once every one settled.
    ReconnectAll { names: Vec<String>, session: String },
    /// `POST /api/mcp/<name>/toggle {sessionId, enabled}`, answered
    /// through [`McpPage::toggle_settled`].
    Toggle {
        name: String,
        session: String,
        enabled: bool,
    },
    /// `POST /api/mcp/<name>/sign-in`, answered through
    /// [`McpPage::sign_in_settled`].
    SignIn {
        id: u64,
        name: String,
        session: String,
    },
    /// Opens the sign-in's page in the system's browser.
    OpenSignIn(String),
    /// [`McpPage::check_sign_in`] in [`SIGN_IN_CHECK_MS`].
    CheckSignIn { id: u64 },
    /// `setTimeout(refresh, ms)`: [`McpPage::refresh`] when it fires.
    RefreshIn { ms: u64 },
    /// `<Link href="/">` (the header's "Chat").
    Navigate(String),
}

/// How often the list is read while a sign-in is open in the browser: the CLI
/// connects the server by itself once the browser comes back to it, and tells
/// nobody.
pub const SIGN_IN_CHECK_MS: u64 = 3000;
/// How many times: ten minutes' worth.
const SIGN_IN_CHECKS: u32 = 200;

/// A sign-in to a server that wants one (GF505). The web page only says that
/// it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignIn {
    id: u64,
    pub name: String,
    session: String,
    pub step: SignInStep,
    pub error: Option<String>,
    checks: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInStep {
    /// Asking for the page to open.
    Starting,
    /// The browser has it; the address it ends on can be pasted.
    Waiting,
    /// That address is on its way.
    Finishing,
    /// It didn't start; the error says why.
    Failed,
}

/// The open `confirm()` before a remove.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub message: String,
    pub scope: String,
    pub name: String,
    /// The root it was asked over: the browser's `confirm()` blocks the
    /// page, so the DELETE goes there even when the root moves under the
    /// dialog (U21p6i4).
    pub cwd: String,
}

/// The page's state (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct McpPage {
    cwd: String,
    /// The first live session in this workspace (`sessionId`).
    session_id: Option<String>,
    sessions_generation: u64,
    list_generation: u64,
    /// The `sessionId` sent with `list_generation`.
    list_session: Option<String>,
    /// Which session `status` was actually read from (CC 2.1.327).
    status_session_id: Option<String>,
    /// Bumped on every successful list read so `reconnect_outcome` can tell a
    /// refreshed status apart from the one seen when Reconnect was pressed.
    status_generation: u64,
    pub configured: Vec<types::ConfiguredServer>,
    /// Unparseable MCP config files (CC 2.1.349).
    pub config_file_errors: Vec<McpConfigFileError>,
    pub status: Vec<LiveStatus>,
    pub status_error: Option<String>,
    /// `useState(true)`.
    pub loading: bool,
    pub error: Option<String>,
    pub show_add: bool,
    pub form: AddForm,
    /// Which form instance is showing (a closed form's late reply leaves a
    /// new one alone).
    form_generation: u64,
    pub reconnecting_all: bool,
    /// The expanded rows, by [`Row::key`].
    open: HashSet<String>,
    /// The rows whose "Raw config" `<details>` is open.
    raw_open: HashSet<String>,
    /// The last failed Remove per scope and name, shown on its row (CC
    /// 2.1.330).
    remove_errors: HashMap<(String, String), String>,
    /// Pending / settled Reconnect attempts per server (CC 2.1.330).
    reconnects: HashMap<String, ReconnectAttempt>,
    pub confirm: Option<Confirm>,
    sign_in: Option<SignIn>,
    sign_ins: u64,
    /// A check's list read hasn't answered yet.
    checking: bool,
}

impl McpPage {
    /// The page mounted over `cwd` (the active workspace's root, `""` for
    /// none), and its first two reads.
    pub fn mount(cwd: &str) -> (McpPage, Vec<Out>) {
        let page = McpPage {
            cwd: cwd.to_owned(),
            session_id: None,
            sessions_generation: 1,
            list_generation: 1,
            list_session: None,
            status_session_id: None,
            status_generation: 0,
            configured: Vec::new(),
            config_file_errors: Vec::new(),
            status: Vec::new(),
            status_error: None,
            loading: true,
            error: None,
            show_add: false,
            form: AddForm::default(),
            form_generation: 0,
            reconnecting_all: false,
            open: HashSet::new(),
            raw_open: HashSet::new(),
            remove_errors: HashMap::new(),
            reconnects: HashMap::new(),
            confirm: None,
            sign_in: None,
            sign_ins: 0,
            checking: false,
        };
        let outs = vec![
            Out::Sessions { generation: 1 },
            Out::List {
                generation: 1,
                cwd: cwd.to_owned(),
                session: None,
            },
        ];
        (page, outs)
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// `useActiveCwd()` changed under the mounted page: the workspace's
    /// root moved (another client's save, another window's move), and the
    /// page stays, as the TS's does once `useWorkspaces`' re-read lands
    /// (U21p6i4). Its `[cwd]` effects run again, in the page's order: the
    /// session lookup (page.tsx:67, an earlier one dropped, `cancelled`)
    /// and the list with the session it has (useMcp.ts:58, the read in
    /// flight aborted), with no "loading…". A lookup that finds another
    /// session reads the list again ([`McpPage::sessions_settled`]). The
    /// rows, the form, the confirm and the writes in flight stay. The same
    /// root does nothing.
    pub fn set_cwd(&mut self, cwd: &str) -> Vec<Out> {
        if self.cwd == cwd {
            return Vec::new();
        }
        self.cwd = cwd.to_owned();
        self.sessions_generation += 1;
        vec![
            Out::Sessions {
                generation: self.sessions_generation,
            },
            self.list(),
        ]
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// True once `status` holds the live list for the current `session_id`
    /// (`statusLoaded`, useMcp.ts:313, CC 2.1.327).
    pub fn status_loaded(&self) -> bool {
        self.session_id.is_some() && self.status_session_id == self.session_id
    }

    /// The last failed Remove error for `name` in `scope`, if any (CC
    /// 2.1.330).
    pub fn remove_error(&self, scope: &str, name: &str) -> Option<&str> {
        self.remove_errors
            .get(&(scope.to_owned(), name.to_owned()))
            .map(String::as_str)
    }

    /// The recorded Reconnect attempt for `name`, if any (CC 2.1.330).
    pub fn reconnect_attempt(&self, name: &str) -> Option<&ReconnectAttempt> {
        self.reconnects.get(name)
    }

    fn status_for(&self, name: &str) -> Option<&LiveStatus> {
        self.status.iter().rev().find(|s| s.name == name)
    }

    /// `reconnectOutcome` for `name` against its live status (CC 2.1.330).
    pub fn reconnect_outcome(&self, name: &str, status: Option<&LiveStatus>) -> ReconnectOutcome {
        types::reconnect_outcome(self.reconnects.get(name), status, self.status_generation)
    }

    /// `merged`: the rows in their order.
    pub fn rows(&self) -> Vec<Row> {
        types::merge(&self.configured, &self.status)
    }

    /// Whether more than one place has a server named `name`.
    pub fn has_same_name(&self, name: &str) -> bool {
        self.rows()
            .iter()
            .any(|r| r.not_used.is_some() && r.server.name == name)
    }

    /// `needsReconnectCount`.
    pub fn needs_reconnect_count(&self) -> usize {
        types::needs_reconnect_count(&self.status)
    }

    /// Whether the header shows "Reconnect all".
    pub fn shows_reconnect_all(&self) -> bool {
        self.session_id.is_some() && self.needs_reconnect_count() > 0
    }

    /// Whether the row is expanded (either manually opened or auto-opened by
    /// a Reconnect failure / still-failing status, page.tsx:334).
    pub fn is_open(&self, name: &str) -> bool {
        self.open.contains(name)
            || self
                .reconnect_outcome(name, self.status_for(name))
                .show_cause
    }

    pub fn is_raw_open(&self, name: &str) -> bool {
        self.raw_open.contains(name)
    }

    fn list(&mut self) -> Out {
        self.list_generation += 1;
        self.list_session = self.session_id.clone();
        Out::List {
            generation: self.list_generation,
            cwd: self.cwd.clone(),
            session: self.session_id.clone(),
        }
    }

    /// The sessions read answered: the body as JSON, or why it failed.
    pub fn sessions_settled(&mut self, generation: u64, reply: Result<Value, String>) -> Vec<Out> {
        if generation != self.sessions_generation {
            return Vec::new();
        }
        let next = reply
            .ok()
            .and_then(|arr| pick_session(&self.cwd, &claudius_core::last_chat::first(arr)));
        if next == self.session_id {
            return Vec::new();
        }
        // `setSessionId` re-runs the list effect, aborting the read in
        // flight.
        self.session_id = next;
        // It was the other session's.
        self.sign_in = None;
        vec![self.list()]
    }

    /// The list read answered.
    pub fn list_settled(&mut self, generation: u64, reply: Result<McpList, String>) {
        if generation != self.list_generation {
            return;
        }
        match reply {
            Ok(d) => {
                self.configured = d.configured;
                self.config_file_errors = d.config_file_errors;
                self.status = d.status;
                self.status_error = d.status_error;
                self.status_session_id = if d.has_status {
                    self.list_session.clone()
                } else {
                    None
                };
                self.status_generation += 1;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
        self.checking = false;
        let signed_in = self.sign_in.as_ref().is_some_and(|s| {
            let status = self.status_for(&s.name);
            status.and_then(LiveStatus::status_str) == Some("connected")
        });
        if signed_in {
            self.sign_in = None;
        }
        // A row that left the list loses its open state (React's key).
        let names: HashSet<String> = self.rows().iter().map(Row::key).collect();
        self.open.retain(|n| names.contains(n));
        self.raw_open.retain(|n| names.contains(n));
    }

    /// `refresh()`: "loading…" and a new read.
    pub fn refresh(&mut self) -> Vec<Out> {
        self.loading = true;
        vec![self.list()]
    }

    /// The header's "Chat" link.
    pub fn chat_link(&self) -> Vec<Out> {
        vec![Out::Navigate("/".into())]
    }

    /// Any `<Link href>` or external link on the page (`/settings#mcp`,
    /// `/plugins`, `https://claude.ai/customize/connectors`).
    pub fn navigate(&self, url: &str) -> Vec<Out> {
        vec![Out::Navigate(url.to_owned())]
    }

    /// The header's "Add": shows or hides the form (hiding drops what was
    /// typed).
    pub fn toggle_add(&mut self) -> Vec<Out> {
        if self.show_add {
            self.close_form();
        } else {
            self.show_add = true;
            self.form = AddForm::default();
            self.form_generation += 1;
        }
        Vec::new()
    }

    /// The form's Cancel.
    pub fn cancel_add(&mut self) -> Vec<Out> {
        self.close_form();
        Vec::new()
    }

    fn close_form(&mut self) {
        self.show_add = false;
        self.form = AddForm::default();
    }

    /// The form's id, which the host keeps its text inputs under.
    pub fn form_generation(&self) -> u64 {
        self.form_generation
    }

    pub fn set_scope(&mut self, scope: Scope) {
        self.form.scope = scope;
    }

    pub fn set_transport(&mut self, transport: Transport) {
        self.form.transport = transport;
    }

    pub fn toggle_always_load(&mut self) {
        self.form.always_load = !self.form.always_load;
    }

    pub fn toggle_bare_elicitation(&mut self) {
        self.form.bare_elicitation = !self.form.bare_elicitation;
    }

    /// Save (or Enter in a field). Nothing while a save is in flight (the
    /// submit button is disabled, which also blocks Enter).
    pub fn submit(&mut self, texts: &Texts) -> Vec<Out> {
        if !self.show_add || self.form.submitting {
            return Vec::new();
        }
        self.form.error = None;
        match self.form.validate(texts) {
            Err(e) => {
                self.form.error = Some(e);
                Vec::new()
            }
            Ok(s) => {
                if let Some(warning) = self.taken(s.scope, &s.name) {
                    let asked = Some((s.scope, s.name.clone()));
                    if self.form.warned != asked {
                        self.form.warned = asked;
                        self.form.error = Some(warning);
                        return Vec::new();
                    }
                }
                self.form.submitting = true;
                vec![Out::Upsert {
                    form: self.form_generation,
                    scope: s.scope,
                    cwd: self.cwd.clone(),
                    name: s.name,
                    config: s.config,
                }]
            }
        }
    }

    /// Another place has a server of this name: which of the two chats will
    /// use. Said before the first Save of it; the next one adds it.
    fn taken(&self, scope: Scope, name: &str) -> Option<String> {
        let new = types::ConfiguredServer::new(scope.as_str(), name, Value::Null);
        // The same place: the server answers that.
        let here = |s: &types::ConfiguredServer| s.name == name && s.place() == new.place();
        if self.configured.iter().any(here) {
            return None;
        }
        let other = self
            .rows()
            .into_iter()
            .find(|r| r.server.name == name && self.configured.iter().any(|s| s.name == name))?;
        let other = other.server;
        let rows = types::merge(&[new, other.clone()], &[]);
        let used = rows
            .iter()
            .find(|r| r.not_used.is_none())?
            .server
            .place()
            .to_owned();
        Some(format!(
            "There is a server named \"{name}\" in {} already. Chats will use the one in {used}. Save again to add it anyway.",
            other.place()
        ))
    }

    /// The save answered (`Ok(())` on success, `Err(msg)` on failure — e.g.
    /// 409 when `.mcp.json` lists servers at the top level, CC 2.1.327).
    pub fn upsert_settled(&mut self, form: u64, reply: Result<(), String>) -> Vec<Out> {
        let mut outs = Vec::new();
        let err = match reply {
            Ok(()) => {
                outs = self.refresh();
                self.show_add = false;
                None
            }
            Err(e) => Some(e),
        };
        // `finally { setSubmitting(false) }` on that form instance.
        if form == self.form_generation {
            if self.show_add {
                self.form.submitting = false;
                if let Some(e) = err {
                    self.form.error = Some(e);
                }
            } else {
                self.form = AddForm::default();
            }
        }
        outs
    }

    /// A row's header: expands or collapses it (collapsing closes its
    /// "Raw config" and dismisses any Reconnect cause, page.tsx:361).
    pub fn toggle_row(&mut self, name: &str) {
        let show_cause = self
            .reconnect_outcome(name, self.status_for(name))
            .show_cause;
        let is_open = self.open.contains(name) || show_cause;
        if is_open {
            self.open.remove(name);
            self.raw_open.remove(name);
            if show_cause {
                self.reconnects.remove(name);
            }
        } else {
            self.open.insert(name.to_owned());
        }
    }

    /// A row's "Raw config" summary.
    pub fn toggle_raw(&mut self, name: &str) {
        if !self.raw_open.remove(name) {
            self.raw_open.insert(name.to_owned());
        }
    }

    /// A row's Reconnect.
    pub fn reconnect(&mut self, name: &str) -> Vec<Out> {
        match &self.session_id {
            Some(session) => {
                self.reconnects.insert(
                    name.to_owned(),
                    ReconnectAttempt {
                        before_generation: self.status_generation,
                        error: None,
                    },
                );
                vec![Out::Reconnect {
                    name: name.to_owned(),
                    session: session.clone(),
                }]
            }
            None => Vec::new(),
        }
    }

    pub fn reconnect_settled(&mut self, name: &str, reply: Result<(), String>) -> Vec<Out> {
        if let Err(e) = reply
            && let Some(attempt) = self.reconnects.get_mut(name)
        {
            attempt.error = Some(e);
        }
        // Refresh either way: a failed reconnect can still change the status.
        vec![Out::RefreshIn { ms: 800 }]
    }

    /// The sign-in going on, for the server it is to.
    pub fn sign_in_to(&self, name: &str) -> Option<&SignIn> {
        self.sign_in.as_ref().filter(|s| s.name == name)
    }

    /// Whether the address box shows, and the sign-in it is for.
    pub fn sign_in_box(&self) -> Option<u64> {
        let s = self.sign_in.as_ref()?;
        matches!(s.step, SignInStep::Waiting | SignInStep::Finishing).then_some(s.id)
    }

    /// A row's "Sign in": asks for the page to open, and opens the row, where
    /// the rest of it is. One started before is given up.
    pub fn sign_in(&mut self, name: &str) -> Vec<Out> {
        let Some(session) = self.session_id.clone() else {
            return Vec::new();
        };
        self.sign_ins += 1;
        let id = self.sign_ins;
        self.open.insert(name.to_owned());
        self.sign_in = Some(SignIn {
            id,
            name: name.to_owned(),
            session: session.clone(),
            step: SignInStep::Starting,
            error: None,
            checks: 0,
        });
        let name = name.to_owned();
        vec![Out::SignIn { id, name, session }]
    }

    fn signing_in(&mut self, id: u64) -> Option<&mut SignIn> {
        self.sign_in.as_mut().filter(|s| s.id == id)
    }

    pub fn sign_in_settled(&mut self, id: u64, reply: Result<Option<String>, String>) -> Vec<Out> {
        let Some(s) = self.signing_in(id) else {
            return Vec::new();
        };
        let failed = match reply {
            // It has one that works: the server only has to be asked again.
            Ok(None) => return self.signed_in(),
            Ok(Some(url)) if is_web(&url) => {
                s.step = SignInStep::Waiting;
                return vec![Out::OpenSignIn(url), Out::CheckSignIn { id }];
            }
            Ok(Some(_)) => "The server's sign-in page isn't a web address.".to_owned(),
            Err(e) => e,
        };
        s.step = SignInStep::Failed;
        s.error = Some(failed);
        Vec::new()
    }

    fn signed_in(&mut self) -> Vec<Out> {
        let done = self.sign_in.take();
        done.map_or_else(Vec::new, |s| self.reconnect(&s.name))
    }

    /// Whether the browser is done: reads the list, without "loading…".
    pub fn check_sign_in(&mut self, id: u64) -> Vec<Out> {
        let checking = self.checking;
        let Some(s) = self.signing_in(id) else {
            return Vec::new();
        };
        s.checks += 1;
        if s.checks > SIGN_IN_CHECKS {
            return Vec::new();
        }
        let read = !checking && s.step == SignInStep::Waiting;
        let mut outs = Vec::new();
        if read {
            outs.push(self.list());
            self.checking = true;
        }
        outs.push(Out::CheckSignIn { id });
        outs
    }

    /// Done with the address box: the sign-in the address is for (its id, the
    /// server and the session), once what was typed can be one. The address
    /// itself stays out of the page's state.
    pub fn finish_sign_in(&mut self, callback: &str) -> Option<(u64, String, String)> {
        let s = self.sign_in.as_mut()?;
        if s.step != SignInStep::Waiting || callback.is_empty() {
            return None;
        }
        if !is_web(callback) {
            s.error = Some(
                "That isn't a web address. Paste the whole address from the browser's address bar."
                    .into(),
            );
            return None;
        }
        s.step = SignInStep::Finishing;
        s.error = None;
        Some((s.id, s.name.clone(), s.session.clone()))
    }

    pub fn finish_settled(&mut self, id: u64, reply: Result<(), String>) -> Vec<Out> {
        let Some(s) = self.signing_in(id) else {
            return Vec::new();
        };
        match reply {
            Ok(()) => self.signed_in(),
            Err(e) => {
                s.step = SignInStep::Waiting;
                s.error = Some(e);
                Vec::new()
            }
        }
    }

    pub fn cancel_sign_in(&mut self) -> Vec<Out> {
        self.sign_in = None;
        Vec::new()
    }

    /// The header's "Reconnect all": every failed / needs-auth server.
    pub fn reconnect_all(&mut self) -> Vec<Out> {
        if self.reconnecting_all {
            return Vec::new();
        }
        let Some(session) = self.session_id.clone() else {
            return Vec::new();
        };
        let names: Vec<String> = self
            .status
            .iter()
            .filter(|s| s.needs_reconnect())
            .map(|s| s.name.clone())
            .collect();
        if names.is_empty() {
            return Vec::new();
        }
        for n in &names {
            self.reconnects.insert(
                n.clone(),
                ReconnectAttempt {
                    before_generation: self.status_generation,
                    error: None,
                },
            );
        }
        self.reconnecting_all = true;
        vec![Out::ReconnectAll { names, session }]
    }

    pub fn reconnect_all_settled(&mut self, errors: HashMap<String, String>) -> Vec<Out> {
        self.reconnecting_all = false;
        for (name, err) in errors {
            if let Some(attempt) = self.reconnects.get_mut(&name) {
                attempt.error = Some(err);
            }
        }
        vec![Out::RefreshIn { ms: 800 }]
    }

    /// A row's Enable / Disable: `enabled` is whether it is disabled now.
    pub fn toggle(&mut self, name: &str) -> Vec<Out> {
        let Some(session) = self.session_id.clone() else {
            return Vec::new();
        };
        let Some(st) = self.status.iter().rev().find(|s| s.name == name) else {
            return Vec::new();
        };
        vec![Out::Toggle {
            name: name.to_owned(),
            session,
            enabled: st.is_disabled(),
        }]
    }

    pub fn toggle_settled(&mut self, ok: bool) -> Vec<Out> {
        if ok {
            vec![Out::RefreshIn { ms: 500 }]
        } else {
            Vec::new()
        }
    }

    /// A row's trash button: asks first.
    pub fn ask_remove(&mut self, scope: &str, name: &str) -> Vec<Out> {
        self.confirm = Some(Confirm {
            message: types::remove_message(name, scope),
            scope: scope.to_owned(),
            name: name.to_owned(),
            cwd: self.cwd.clone(),
        });
        Vec::new()
    }

    /// The `confirm()`'s answer: the DELETE goes to the root it was asked
    /// over.
    pub fn answer_remove(&mut self, yes: bool) -> Vec<Out> {
        let Some(c) = self.confirm.take() else {
            return Vec::new();
        };
        if !yes {
            return Vec::new();
        }
        vec![Out::Remove {
            scope: c.scope,
            cwd: c.cwd,
            name: c.name,
        }]
    }

    pub fn remove_settled(
        &mut self,
        scope: &str,
        name: &str,
        reply: Result<(), String>,
    ) -> Vec<Out> {
        let row = (scope.to_owned(), name.to_owned());
        match reply {
            Ok(()) => {
                self.remove_errors.remove(&row);
                self.refresh()
            }
            Err(e) => {
                self.remove_errors.insert(row, e);
                Vec::new()
            }
        }
    }
}

/// An `http(s)` address: the only kind that is opened, or taken from the box.
fn is_web(url: &str) -> bool {
    let scheme = url.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    matches!(scheme.as_deref(), Some("http" | "https"))
}

/// The page's session pick (page.tsx:70): of the live sessions, the first
/// whose `cwd` is this workspace's, its `id`. None with no cwd
/// (GF389).
/// Anything but an array is none; a `null` entry before the match throws
/// (`s.cwd`), which the page reads as none too.
pub fn pick_session(cwd: &str, arr: &Value) -> Option<String> {
    let arr = arr.as_array().filter(|_| !cwd.is_empty())?;
    let mut found = None;
    for s in arr {
        if s.is_null() {
            return None;
        }
        if s.get("cwd").and_then(Value::as_str) == Some(cwd) {
            found = Some(s);
            break;
        }
    }
    let found = found?;
    // `match?.id ?? null`, then used where only a truthy id counts.
    let id = found
        .get("id")
        .filter(|id| claudius_agent::js::truthy(id))?;
    Some(claudius_agent::js::to_string(Some(id)))
}
