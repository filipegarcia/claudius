//! [`AgentsPage`]: `app/[workspaceId]/agents/page.tsx` as a model without
//! GPUI. Each action returns the [`Out`]s to carry out (the requests, a
//! navigation); each reply comes back through its `*_settled` method.
//!
//! The page's rules, as the TS runs them:
//! - mounting reads the list (`refresh`, page.tsx:80) and the live sessions
//!   (page.tsx:111); Refresh reads the list again. A read shows "loading…"
//!   and clears the error; it never auto-selects. Flipping the scope toggle
//!   only filters (`refresh` is memoized on `[cwd]` alone);
//! - the list shows one scope (`account` the user's, `workspace` the
//!   project's, page.tsx:235), filtered by the trimmed, lower-cased search
//!   (page.tsx:346); the count is the shown scope's, unfiltered
//!   (page.tsx:239);
//! - the draft is the opened file's `raw` (`""` when it isn't listed) each
//!   time another agent is opened, and only then (page.tsx:166-180):
//!   re-reads leave it alone; typing and the "Isolated worktree" toggle
//!   make it dirty; Save is enabled only when dirty;
//! - Save sends the draft; ok clears dirty, unless more was typed meanwhile
//!   or another agent is open by then (GF187, GF373), then re-reads; a refusal
//!   shows `body.error ?? "save failed: <status>"` in the header
//!   (page.tsx:182);
//! - another agent doesn't replace unsaved text without asking, nor does an
//!   agent just created (GF375; the TS drops the text);
//! - Delete asks `confirm()`; ok drops the selection when it was the
//!   deleted agent and re-reads; a refusal does nothing (page.tsx:198);
//! - "New agent" asks `prompt()` for a name; an empty answer or a cancel
//!   does nothing, a name failing `/^[\w.\-]+$/` gets the `alert()`; else
//!   the template goes out, and ok re-reads then opens it; a refusal does
//!   nothing (page.tsx:211);
//! - the banner: the first live session whose `cwd` is this workspace's,
//!   then the SDK's agents of that session (page.tsx:111-138);
//! - a new root under the page (the workspace's `rootPath` moved,
//!   U21p6i4) keeps the scope toggle, the search and the listings until
//!   the new read lands, and runs the TS's `[cwd]` code again: the
//!   render-phase reset (page.tsx:146-158: no agent open, so no draft, no
//!   error, no SDK banner state), the read (`refresh` is memoized on
//!   `[cwd]`, page.tsx:80-104) and the session lookup (page.tsx:111-138).
//!   A lookup for a root the page left is dropped (its `cancelled`), and
//!   so is a list read sent over it (the TS's reads have no abort, so its
//!   late reply would show the old root's agents).
//!
//! With no workspace (`cwd` empty) the reads still run but save, delete and
//! create do nothing (page.tsx:183, :199, :213).

use serde_json::Value;

use crate::data::{LoadedReply, Reply};
use crate::frontmatter;
use crate::types::{
    self, AgentFile, AgentScope, CREATE_NAME_RULE, IaScope, LoadedAgent, ScopeFiles,
    is_creatable_name, react_text,
};

/// The opened agent (`active`, page.tsx:62).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Active {
    pub scope: AgentScope,
    pub name: String,
}

/// The page's `prompt()` / `alert()` / `confirm()`, drawn over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    /// "New agent name …": the create prompt for that scope, over the root
    /// it was asked over (`prompt()` blocks the page, U21p6i4).
    Create { scope: AgentScope, cwd: String },
    /// An `alert()`.
    Alert { message: String },
    /// The delete `confirm()`.
    Delete {
        message: String,
        scope: AgentScope,
        name: String,
        /// The root it was asked over: the browser's `confirm()` blocks the
        /// page, so its DELETE goes there even when the root moves under
        /// the dialog (U21p6i4).
        cwd: String,
    },
    /// Another agent is about to replace unsaved text (GF375; page.tsx drops
    /// it).
    Discard {
        message: String,
        scope: AgentScope,
        name: String,
    },
}

/// What runs once a re-read settles (the code after `await refresh()`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    Nothing,
    /// `onCreate`: `setActive({ scope, name })`.
    Created {
        scope: AgentScope,
        name: String,
    },
}

/// Which handler a `PUT` came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Put {
    /// The agent saved, over which root, and the text sent.
    Save {
        agent: Active,
        cwd: String,
        raw: String,
    },
    Create {
        scope: AgentScope,
        name: String,
    },
}

/// What the page asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/agents?cwd=`, answered through [`AgentsPage::list_settled`]
    /// with the same `cwd`.
    List { cwd: String, after: After },
    /// `PUT /api/agents {scope, cwd, name, raw}`, answered through
    /// [`AgentsPage::put_settled`].
    Put {
        put: Put,
        scope: AgentScope,
        cwd: String,
        name: String,
        raw: String,
    },
    /// `DELETE /api/agents/<name>?scope=&cwd=`, answered through
    /// [`AgentsPage::delete_settled`].
    Delete {
        scope: AgentScope,
        cwd: String,
        name: String,
    },
    /// `GET /api/sessions`, answered through
    /// [`AgentsPage::sessions_settled`] with the lookup's ticket.
    Sessions { ticket: u64 },
    /// `GET /api/sessions/<id>/agents`, answered through
    /// [`AgentsPage::session_agents_settled`] with the lookup's ticket.
    SessionAgents { id: String, ticket: u64 },
    /// `<Link href="/">` (the header's "Chat").
    Navigate(String),
}

/// The page's state (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct AgentsPage {
    cwd: String,
    pub ia_scope: IaScope,
    pub scopes: Vec<ScopeFiles>,
    pub active: Option<Active>,
    pub draft: String,
    /// The file's text the draft is over.
    over: String,
    pub dirty: bool,
    /// Bumped whenever the draft is replaced other than by typing (another
    /// agent opened, the isolation toggle), so the textarea takes it.
    pub draft_rev: u64,
    /// `useState(true)`.
    pub loading: bool,
    pub error: Option<String>,
    pub query: String,
    /// `sessionId`: `match?.id ?? null` of the live session in this
    /// workspace.
    pub session_id: Option<Value>,
    /// `loadedAgents` (`null` until the SDK answers).
    pub loaded_agents: Option<Vec<LoadedAgent>>,
    /// `loadedError` when truthy.
    pub loaded_error: Option<String>,
    pub show_loaded: bool,
    pub dialog: Option<Dialog>,
    /// The latest session lookup's ticket: a lookup (and its SDK read) for
    /// a root the page has left is dropped (the effect's `cancelled`).
    lookup: u64,
}

/// What the banner under the header shows (page.tsx:295-340).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Banner<'a> {
    /// No live session in this workspace.
    NoSession,
    /// The SDK's list failed.
    Unavailable(&'a str),
    /// Waiting for the SDK's list.
    Loading,
    /// The toggle and, when open, the list.
    Loaded {
        agents: &'a [LoadedAgent],
        open: bool,
    },
}

impl AgentsPage {
    /// The page mounted over `cwd` (the active workspace's root, `""` for
    /// none), and its first reads.
    pub fn mount(cwd: &str) -> (AgentsPage, Vec<Out>) {
        let mut page = AgentsPage {
            cwd: cwd.to_owned(),
            ia_scope: IaScope::Workspace,
            scopes: Vec::new(),
            active: None,
            draft: String::new(),
            over: String::new(),
            dirty: false,
            draft_rev: 0,
            loading: true,
            error: None,
            query: String::new(),
            session_id: None,
            loaded_agents: None,
            loaded_error: None,
            show_loaded: false,
            dialog: None,
            lookup: 1,
        };
        let mut outs = page.refresh();
        outs.push(Out::Sessions { ticket: 1 });
        (page, outs)
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// `useActiveCwd()` changed under the mounted page: the workspace's
    /// root moved (another client's save, another window's move), and the
    /// page stays, as the TS's does once `useWorkspaces`' re-read lands
    /// (U21p6i4). Its `[cwd]` code runs again: the render-phase reset
    /// (page.tsx:146-158: `active`, `dirty`, `error`, the SDK's list, its
    /// error, `sessionId` and `showLoaded`; the draft follows `active`,
    /// :166-180), the read ("loading…", page.tsx:80) and the session lookup
    /// (page.tsx:111), whose earlier run is dropped. The scope toggle, the
    /// search, the listings (until the read lands), an open dialog and the
    /// writes in flight stay. The same root does nothing.
    pub fn set_cwd(&mut self, cwd: &str) -> Vec<Out> {
        if self.cwd == cwd {
            return Vec::new();
        }
        self.cwd = cwd.to_owned();
        self.set_active(None);
        self.dirty = false;
        self.session_id = None;
        self.loaded_agents = None;
        self.loaded_error = None;
        self.show_loaded = false;
        self.lookup += 1;
        let mut outs = self.refresh();
        outs.push(Out::Sessions {
            ticket: self.lookup,
        });
        outs
    }

    /// `refresh()` (page.tsx:80): "loading…", the error cleared, the read.
    pub fn refresh(&mut self) -> Vec<Out> {
        self.read(After::Nothing)
    }

    fn read(&mut self, after: After) -> Vec<Out> {
        self.loading = true;
        self.error = None;
        vec![Out::List {
            cwd: self.cwd.clone(),
            after,
        }]
    }

    /// A read over `cwd` landed (page.tsx:86-94). Its `after` runs once it
    /// settled, whatever it answered (`refresh` catches its own errors). A
    /// read over a root the page has since left is dropped (U21p6i4).
    pub fn list_settled(
        &mut self,
        cwd: &str,
        reply: Result<Vec<ScopeFiles>, String>,
        after: After,
    ) -> Vec<Out> {
        if cwd != self.cwd {
            return Vec::new();
        }
        match reply {
            Ok(scopes) => self.scopes = scopes,
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
        // Unsaved text stays open; the new agent is in the list.
        if let After::Created { scope, name } = after
            && !self.dirty
        {
            self.set_active(Some(Active { scope, name }));
        }
        if self.dirty
            && let Some(f) = self.active_file()
            && f.raw != self.over
        {
            let (raw, name) = (f.raw.clone(), f.name.clone());
            self.error = Some(claudius_dialog::changed_notice(&name));
            self.over = raw;
        }
        Vec::new()
    }

    /// `setActive`, and the draft that follows a new key (page.tsx:166-180):
    /// the file's `raw` in the current listings, not dirty.
    fn set_active(&mut self, active: Option<Active>) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.draft = self
            .active_file()
            .map(|f| f.raw.clone())
            .unwrap_or_default();
        self.over = self.draft.clone();
        self.dirty = false;
        self.draft_rev += 1;
    }

    /// The live sessions answered (page.tsx:116-122): the first whose
    /// `cwd` is this workspace's; its truthy `id` reads the SDK's list. A
    /// lookup for a root the page has left is dropped (`cancelled`).
    pub fn sessions_settled(&mut self, ticket: u64, reply: Result<Value, String>) -> Vec<Out> {
        if ticket != self.lookup {
            return Vec::new();
        }
        let arr = match reply {
            Ok(arr) => claudius_core::last_chat::first(arr),
            Err(e) => {
                self.loaded_error = Some(e).filter(|e| !e.is_empty());
                return Vec::new();
            }
        };
        let sid = match pick_session(&self.cwd, &arr) {
            Ok(sid) => sid,
            Err(e) => {
                self.loaded_error = Some(e);
                return Vec::new();
            }
        };
        self.session_id = sid;
        match &self.session_id {
            Some(id) if claudius_agent::js::truthy(id) => vec![Out::SessionAgents {
                id: claudius_agent::js::to_string(Some(id)),
                ticket,
            }],
            _ => Vec::new(),
        }
    }

    /// The SDK's list answered (page.tsx:124-132); one of a lookup for a
    /// root the page has left is dropped (`cancelled`).
    pub fn session_agents_settled(&mut self, ticket: u64, reply: LoadedReply) -> Vec<Out> {
        if ticket != self.lookup {
            return Vec::new();
        }
        match reply {
            LoadedReply::Agents(a) => self.loaded_agents = Some(a),
            LoadedReply::Error(e) => self.loaded_error = Some(e).filter(|e| !e.is_empty()),
            LoadedReply::Silent => {}
        }
        Vec::new()
    }

    /// What the banner shows.
    pub fn banner(&self) -> Banner<'_> {
        if self.session_id.is_none() {
            Banner::NoSession
        } else if let Some(e) = &self.loaded_error {
            Banner::Unavailable(e)
        } else if let Some(agents) = &self.loaded_agents {
            Banner::Loaded {
                agents,
                open: self.show_loaded,
            }
        } else {
            Banner::Loading
        }
    }

    /// The banner's toggle (page.tsx:306).
    pub fn toggle_loaded(&mut self) {
        self.show_loaded = !self.show_loaded;
    }

    /// The scope toggle: it only filters.
    pub fn set_ia_scope(&mut self, side: IaScope) {
        self.ia_scope = side;
    }

    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_owned();
    }

    /// `query.trim().toLowerCase()` (page.tsx:241).
    pub fn q(&self) -> String {
        claudius_core::js_string::to_lower(claudius_agent::js::trim(&self.query))
    }

    /// The shown scope's listings (page.tsx:235).
    pub fn visible_scopes(&self) -> Vec<&ScopeFiles> {
        let want = self.ia_scope.agent_scope();
        self.scopes.iter().filter(|s| s.scope == want).collect()
    }

    /// The header's count: the shown scope's files, unfiltered.
    pub fn total_files(&self) -> usize {
        self.visible_scopes().iter().map(|s| s.files.len()).sum()
    }

    /// A listing's rows under the search (page.tsx:346).
    pub fn shown<'a>(&self, scope: &'a ScopeFiles) -> Vec<&'a AgentFile> {
        let q = self.q();
        if q.is_empty() {
            scope.files.iter().collect()
        } else {
            scope.files.iter().filter(|f| f.matches(&q)).collect()
        }
    }

    /// An emptied listing's line (page.tsx:371).
    pub fn empty_line(&self) -> &'static str {
        if self.q().is_empty() {
            "No agents yet."
        } else {
            "No agents match."
        }
    }

    /// The opened agent's listed file, when it is listed.
    pub fn active_file(&self) -> Option<&AgentFile> {
        let a = self.active.as_ref()?;
        self.scopes
            .iter()
            .find(|s| s.scope == a.scope)?
            .files
            .iter()
            .find(|f| f.name == a.name)
    }

    pub fn is_active(&self, f: &AgentFile) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.scope == f.scope && a.name == f.name)
    }

    /// A row's click (page.tsx:426). Over another agent's unsaved text it
    /// asks first.
    pub fn select(&mut self, scope: AgentScope, name: &str) {
        let other = (self.active.as_ref()).filter(|a| a.scope != scope || a.name != name);
        if let Some(a) = other.filter(|_| self.dirty) {
            self.dialog = Some(Dialog::Discard {
                message: claudius_dialog::discard_question(&[&a.name]),
                scope,
                name: name.to_owned(),
            });
            return;
        }
        self.open(scope, name);
    }

    fn open(&mut self, scope: AgentScope, name: &str) {
        self.set_active(Some(Active {
            scope,
            name: name.to_owned(),
        }));
    }

    /// The textarea's `onChange` (page.tsx:524).
    pub fn edit(&mut self, draft: &str) {
        if self.active.is_none() {
            return;
        }
        self.draft = draft.to_owned();
        self.dirty = true;
    }

    /// The "Isolated worktree" checkbox: `hasIsolationWorktree(draft)`.
    pub fn isolated(&self) -> bool {
        frontmatter::has_isolation_worktree(&self.draft)
    }

    /// The checkbox's `onChange` (page.tsx:498): the flag set or cleared
    /// in the draft, which turns dirty either way.
    pub fn set_isolated(&mut self, on: bool) {
        if self.active.is_none() {
            return;
        }
        self.draft = frontmatter::set_isolation_worktree(&self.draft, on);
        self.dirty = true;
        self.draft_rev += 1;
    }

    /// Save's `disabled={!dirty}` (page.tsx:515).
    pub fn can_save(&self) -> bool {
        self.active.is_some() && self.dirty
    }

    /// Save (`onSave`, page.tsx:182).
    pub fn save(&mut self) -> Vec<Out> {
        if !self.can_save() || self.cwd.is_empty() {
            return Vec::new();
        }
        let Some(a) = &self.active else {
            return Vec::new();
        };
        vec![Out::Put {
            put: Put::Save {
                agent: a.clone(),
                cwd: self.cwd.clone(),
                raw: self.draft.clone(),
            },
            scope: a.scope,
            cwd: self.cwd.clone(),
            name: a.name.clone(),
            raw: self.draft.clone(),
        }]
    }

    /// A `PUT` answered.
    pub fn put_settled(&mut self, put: Put, reply: Reply) -> Vec<Out> {
        match (put, reply) {
            (Put::Save { agent, cwd, raw }, Reply::Ok) => {
                if self.active.as_ref() == Some(&agent) && self.cwd == cwd {
                    self.dirty = self.draft != raw;
                    self.over = raw;
                }
                self.refresh()
            }
            (Put::Save { .. }, Reply::Failed { status, error }) => {
                // `setError(body.error ?? `save failed: ${res.status}`)`,
                // shown when truthy.
                self.error = match error {
                    None => Some(format!("save failed: {status}")),
                    Some(e) if claudius_agent::js::truthy(&e) => Some(react_text(&e)),
                    Some(_) => None,
                };
                Vec::new()
            }
            (Put::Create { scope, name }, Reply::Ok) => self.read(After::Created { scope, name }),
            (Put::Save { .. }, Reply::Rejected(e)) => {
                self.error = Some(format!("save failed: {e}"));
                Vec::new()
            }
            // A refused create, and its uncaught rejection: nothing.
            (Put::Create { .. }, Reply::Failed { .. }) | (_, Reply::Rejected(_)) => Vec::new(),
        }
    }

    /// Delete (page.tsx:507): the `confirm()`.
    pub fn ask_delete(&mut self) {
        if self.cwd.is_empty() {
            return;
        }
        let Some(a) = &self.active else {
            return;
        };
        self.dialog = Some(Dialog::Delete {
            message: types::delete_message(a.scope, &a.name),
            scope: a.scope,
            name: a.name.clone(),
            cwd: self.cwd.clone(),
        });
    }

    /// The `confirm()`'s answer: the DELETE goes to the root it was asked
    /// over.
    pub fn answer_delete(&mut self, ok: bool) -> Vec<Out> {
        let Some(Dialog::Delete {
            scope, name, cwd, ..
        }) = self.dialog.take()
        else {
            return Vec::new();
        };
        if !ok {
            return Vec::new();
        }
        vec![Out::Delete { scope, cwd, name }]
    }

    /// A `confirm()`'s answer, whichever it was.
    pub fn answer_confirm(&mut self, ok: bool) -> Vec<Out> {
        let Some(Dialog::Discard { scope, name, .. }) = &self.dialog else {
            return self.answer_delete(ok);
        };
        let (scope, name) = (*scope, name.clone());
        self.dialog = None;
        if ok {
            self.open(scope, &name);
        }
        Vec::new()
    }

    /// The agent with unsaved text, by name.
    pub fn unsaved(&self) -> Option<&str> {
        Some(&self.active.as_ref().filter(|_| self.dirty)?.name)
    }

    /// The page again, as it was left with unsaved text: what it waited for
    /// is gone, and the list is read again.
    pub fn resume(&mut self, cwd: &str) -> Vec<Out> {
        self.cwd = cwd.to_owned();
        self.query.clear();
        self.dialog = None;
        self.draft_rev += 1;
        let mut outs = self.refresh();
        self.lookup += 1;
        outs.push(Out::Sessions {
            ticket: self.lookup,
        });
        outs
    }

    /// A `DELETE` answered (page.tsx:205-208): only ok does anything.
    pub fn delete_settled(&mut self, scope: AgentScope, name: &str, reply: Reply) -> Vec<Out> {
        if reply != Reply::Ok {
            return Vec::new();
        }
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.scope == scope && a.name == name)
        {
            self.set_active(None);
        }
        self.refresh()
    }

    /// A scope's "New agent" (page.tsx:361): the `prompt()`.
    pub fn start_create(&mut self, scope: AgentScope) {
        self.dialog = Some(Dialog::Create {
            scope,
            cwd: self.cwd.clone(),
        });
    }

    /// The `prompt()`'s answer: `None` for Cancel. The PUT goes to the root
    /// it was asked over.
    pub fn answer_create(&mut self, answer: Option<&str>) -> Vec<Out> {
        let Some(Dialog::Create { scope, cwd }) = self.dialog.take() else {
            return Vec::new();
        };
        let Some(name) = answer.filter(|n| !n.is_empty()) else {
            return Vec::new();
        };
        if cwd.is_empty() {
            return Vec::new();
        }
        if !is_creatable_name(name) {
            self.dialog = Some(Dialog::Alert {
                message: CREATE_NAME_RULE.into(),
            });
            return Vec::new();
        }
        vec![Out::Put {
            put: Put::Create {
                scope,
                name: name.to_owned(),
            },
            scope,
            cwd,
            name: name.to_owned(),
            raw: types::template_for(name),
        }]
    }

    /// The `alert()`'s OK.
    pub fn dismiss_alert(&mut self) {
        if matches!(self.dialog, Some(Dialog::Alert { .. })) {
            self.dialog = None;
        }
    }

    /// The header's "Chat" (`<Link href="/">`).
    pub fn chat_link(&mut self) -> Vec<Out> {
        vec![Out::Navigate("/".into())]
    }
}

/// The banner's session pick (page.tsx:117-119): `arr.find((s) => s.cwd
/// === cwd)` over an array (anything else is no match), then
/// `match?.id ?? null`. `Err` is the `TypeError` a `null` entry before the
/// match throws (`s.cwd`).
pub fn pick_session(cwd: &str, arr: &Value) -> Result<Option<Value>, String> {
    let Some(arr) = arr.as_array() else {
        return Ok(None);
    };
    for s in arr {
        if s.is_null() {
            return Err("Cannot read properties of null (reading 'cwd')".into());
        }
        if s.get("cwd").and_then(Value::as_str) == Some(cwd) {
            return Ok(s.get("id").filter(|id| !id.is_null()).cloned());
        }
    }
    Ok(None)
}
