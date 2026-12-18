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
//!   doesn't leaves the form open with Save enabled again (the TS shows no
//!   error); a remove that answers ok refreshes;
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

use std::collections::HashSet;

use serde_json::Value;

use crate::form::{AddForm, Texts, Transport};
use crate::types::{self, LiveStatus, McpList, Row, Scope};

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
    /// `setTimeout(refresh, ms)`: [`McpPage::refresh`] when it fires.
    RefreshIn { ms: u64 },
    /// `<Link href="/">` (the header's "Chat").
    Navigate(String),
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
    pub configured: Vec<types::ConfiguredServer>,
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
    /// The expanded rows, by name.
    open: HashSet<String>,
    /// The rows whose "Raw config" `<details>` is open.
    raw_open: HashSet<String>,
    pub confirm: Option<Confirm>,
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
            configured: Vec::new(),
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
            confirm: None,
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

    /// `merged`: the rows in their order.
    pub fn rows(&self) -> Vec<Row> {
        types::merge(&self.configured, &self.status)
    }

    /// `needsReconnectCount`.
    pub fn needs_reconnect_count(&self) -> usize {
        types::needs_reconnect_count(&self.status)
    }

    /// Whether the header shows "Reconnect all".
    pub fn shows_reconnect_all(&self) -> bool {
        self.session_id.is_some() && self.needs_reconnect_count() > 0
    }

    pub fn is_open(&self, name: &str) -> bool {
        self.open.contains(name)
    }

    pub fn is_raw_open(&self, name: &str) -> bool {
        self.raw_open.contains(name)
    }

    fn list(&mut self) -> Out {
        self.list_generation += 1;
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
        let next = reply.ok().and_then(|arr| pick_session(&self.cwd, &arr));
        if next == self.session_id {
            return Vec::new();
        }
        // `setSessionId` re-runs the list effect, aborting the read in
        // flight.
        self.session_id = next;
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
                self.status = d.status;
                self.status_error = d.status_error;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
        // A row that left the list loses its open state (React's key).
        let names: HashSet<String> = self.rows().into_iter().map(|r| r.server.name).collect();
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

    /// The save answered (`res.ok`; a rejected fetch is `false`).
    pub fn upsert_settled(&mut self, form: u64, ok: bool) -> Vec<Out> {
        let mut outs = Vec::new();
        if ok {
            outs = self.refresh();
            self.show_add = false;
        }
        // `finally { setSubmitting(false) }` on that form instance.
        if form == self.form_generation {
            if self.show_add {
                self.form.submitting = false;
            } else {
                self.form = AddForm::default();
            }
        }
        outs
    }

    /// A row's header: expands or collapses it (collapsing closes its
    /// "Raw config").
    pub fn toggle_row(&mut self, name: &str) {
        if !self.open.remove(name) {
            self.open.insert(name.to_owned());
        } else {
            self.raw_open.remove(name);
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
            Some(session) => vec![Out::Reconnect {
                name: name.to_owned(),
                session: session.clone(),
            }],
            None => Vec::new(),
        }
    }

    pub fn reconnect_settled(&mut self, ok: bool) -> Vec<Out> {
        if ok {
            vec![Out::RefreshIn { ms: 800 }]
        } else {
            Vec::new()
        }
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
        self.reconnecting_all = true;
        vec![Out::ReconnectAll { names, session }]
    }

    pub fn reconnect_all_settled(&mut self) -> Vec<Out> {
        self.reconnecting_all = false;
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

    pub fn remove_settled(&mut self, ok: bool) -> Vec<Out> {
        if ok { self.refresh() } else { Vec::new() }
    }
}

/// The page's session pick (page.tsx:70): of the live sessions, the first
/// whose `cwd` is this workspace's (`arr[0]` with no cwd), its `id`.
/// Anything but an array is none; a `null` entry before the match throws
/// (`s.cwd`), which the page reads as none too.
pub fn pick_session(cwd: &str, arr: &Value) -> Option<String> {
    let arr = arr.as_array()?;
    let found = if cwd.is_empty() {
        arr.first()
    } else {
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
        found
    }?;
    // `match?.id ?? null`, then used where only a truthy id counts.
    let id = found
        .get("id")
        .filter(|id| claudius_agent::js::truthy(id))?;
    Some(claudius_agent::js::to_string(Some(id)))
}
