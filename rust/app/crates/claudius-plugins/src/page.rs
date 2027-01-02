//! [`PluginsPage`]: `app/plugins/page.tsx` and its `usePlugins` hook as a
//! model without GPUI. Each action returns the [`Out`]s to carry out (the
//! requests, a timer, a navigation); each reply comes back through its
//! `*_settled` method.
//!
//! The page's rules, as the TS runs them:
//! - mounting over a workspace (`useActiveCwd`) asks `/api/sessions` for
//!   the live session of that cwd (page.tsx:62-82), reads the list with no
//!   session (usePlugins.ts:72) and reads the catalog (usePlugins.ts:93);
//!   a session found re-reads the list with it (the `refresh` callback
//!   changes with `sessionId`);
//! - a list read shows "loading…" and clears the error; a failed one shows
//!   `HTTP <status>` or the error's message and keeps the last data
//!   (usePlugins.ts:44-69). Overlapping reads land in arrival order;
//! - the scope tabs (page.tsx:162-186) pick the scope the installed list's
//!   "enabled here" boxes read and write; a switch clears the toggle's
//!   error;
//! - a toggle POSTs the scope's change; ok re-reads, then clears the
//!   toggle error; a refusal (e.g. the CC 2.1.295 422) shows it above the
//!   list (page.tsx:252-255). The error is dropped once the active scope's
//!   file loads again (page.tsx:117-124);
//! - Reload needs a session; ok re-reads (usePlugins.ts:188-195);
//! - the install form sends `/plugin install <ref>` (with
//!   ` --marketplace <source>` when one is typed) to the session's chat;
//!   ok shows the sent line, clears both fields and re-reads after 2, 5
//!   and 10 s (CC 2.1.268 G7); a refusal shows its error. A catalog row's
//!   Install sends its `name@marketplace` and shows "Sending…" until the
//!   answer, whatever it is (page.tsx:619-631);
//! - the catalog filters by category chip and by the search over name,
//!   display name, description, category and marketplace (page.tsx:489);
//! - an open row of a plugin that declares `userConfig` shows the options
//!   form (U13p1, page.tsx:886-896 and :911-1029; the rules are
//!   [`crate::options`]'s). Each edit POSTs one `plugin-config` change to
//!   the active scope: a checkbox on its click, the enum select on a pick,
//!   a text or number field when it loses focus (changed or not). Ok
//!   re-reads the list, then clears the form's error; a refusal (the
//!   CC 2.1.295 422) shows above the options. The form is remounted per
//!   scope (`key={scope}`) and with its row, which drops the error and
//!   gives the fields their values again ([`Form::key`]);
//! - the Marketplaces section (U13p2, page.tsx:265-276 and :1031-1315; the
//!   rules are [`crate::marketplaces`]'s) is mounted while the active
//!   scope is listed. It shows that scope's extra, allowed and blocked
//!   sources; its add form's name, kind and source, and its three error
//!   lines, are the section's own state, so they stay across a scope
//!   switch. Add POSTs `add-extra` with the name as typed and the source
//!   over the trimmed text, when the name and source are filled and
//!   neither lint speaks (the button's `disabled` and the form's submit
//!   guard); ok re-reads the list and then clears both fields, a refusal
//!   shows under the form. A row's Remove POSTs `remove-extra` /
//!   `remove-policy` for the active scope; ok re-reads, a refusal shows
//!   under the extra list or under that policy list. Each of those clears
//!   its own error line first;
//! - a new root under the page (the active workspace's `rootPath` moved,
//!   or another workspace became the active one, U21p6i4) keeps
//!   everything but the toggle's error, which belongs to
//!   the old root's settings file (`toggleErrorCtx`, page.tsx:117-124),
//!   and runs the `[cwd]` effects again: the session lookup (page.tsx:62-82,
//!   an earlier one dropped, `cancelled`) and the list with the session it
//!   has ("loading…", usePlugins.ts:44-77). The answer of a list read
//!   sent over the old root is dropped, though it still ends "loading…"
//!   and its follow-up still runs. The catalog isn't read again
//!   (`refreshAvailable` has no deps).
//!
//! A fetch that rejects (no answer at all) is uncaught in the TS: the
//! page stays as it was ("Sending…" included).

use std::collections::{BTreeMap, BTreeSet};

use claudius_core::plugins::PluginLoadError;
use serde_json::{Map, Value};

use crate::data::Reply;
use crate::marketplaces::{self, ExtraView, Kind, Op, Policy, SourceView, Target};
use crate::options::{self, ConfigOption, Control};
use crate::types::{
    self, AvailablePlugin, InstalledPlugin, Listing, Row, Scope, ScopeView, SessionRow,
};

/// Where an install came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The "Install a plugin" form, with the ref it composed.
    Form { composed: String },
    /// A catalog row's Install.
    Catalog,
}

/// What runs once a list read settles (the code after `await refresh()`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    Nothing,
    /// A toggle that answered ok: its `setToggleError(null)`.
    Toggled,
    /// An option edit that answered ok: the form's `setError(null)`, when
    /// that form is still the mounted one.
    OptionSaved {
        plugin_id: String,
        form: u64,
    },
    /// An add that answered ok: `setName("")` and `setRef("")`
    /// (page.tsx:1313-1314), when that section is still the mounted one.
    MarketAdded {
        mount: u64,
    },
    /// A marketplace removal's follow-up refresh finished (CC 2.1.330):
    /// clears the in-flight double-click guard (`.finally(() => setRemoving(...))`).
    MarketRemoved {
        target: Target,
        mount: u64,
    },
}

/// What a marketplace Remove `confirm()` will execute when confirmed (CC 2.1.330).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingRemove {
    Extra {
        name: String,
        mount: u64,
    },
    Policy {
        list: Policy,
        index: usize,
        expected: SourceView,
        mount: u64,
    },
}

/// The open `confirm()` before removing a marketplace or policy entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketConfirm {
    pub message: String,
    pub scope: Scope,
    pub cwd: String,
    pub action: PendingRemove,
}

/// The Marketplaces section's own state (`ExtraList`'s and the two
/// `PolicyList`s' `useState`s).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Markets {
    /// The mount: a new one each time the section mounts (the active scope
    /// is listed again). An answer to an older mount's request doesn't
    /// touch this one.
    pub mount: u64,
    /// The add form's name, as typed.
    pub name: String,
    /// The add form's `<select>`.
    pub kind: Kind,
    /// The add form's source, as typed.
    pub reference: String,
    /// `ExtraList`'s error: the last refused add or remove.
    pub error: Option<String>,
    /// The allowed list's error.
    pub strict_error: Option<String>,
    /// The blocked list's error.
    pub blocked_error: Option<String>,
    /// CC 2.1.330 — the extra marketplace whose Remove is in flight.
    pub removing_extra: Option<String>,
    /// CC 2.1.330 — a Remove in flight on the allowed policy list.
    pub removing_strict: bool,
    /// CC 2.1.330 — a Remove in flight on the blocked policy list.
    pub removing_blocked: bool,
}

/// One mounted `PluginOptionsForm`: an open row's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    /// The mount: a new one for each time React mounts the form (the row
    /// opens, the scope changes, the plugin's options come back). The view
    /// makes the form's fields anew for a new key, and an answer to an
    /// older mount's edit doesn't touch this one's error.
    pub key: u64,
    /// The last refused edit (page.tsx:927).
    pub error: Option<String>,
}

/// One option of a form, as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionRow {
    pub name: String,
    /// `o.title ?? o.name`.
    pub label: String,
    pub description: Option<String>,
    pub control: Control,
}

/// A row's options form, as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionsForm {
    pub key: u64,
    /// `(user)`: the scope the edits write.
    pub scope_tag: String,
    pub error: Option<String>,
    pub rows: Vec<OptionRow>,
}

/// What the page asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/sessions`, answered through [`PluginsPage::sessions_settled`]
    /// with the same `ticket` (a lookup for a root the page left is
    /// dropped, the effect's `cancelled`).
    Sessions { ticket: u64 },
    /// `GET /api/plugins?cwd=&sessionId=`, answered through
    /// [`PluginsPage::list_settled`].
    List {
        cwd: String,
        session_id: Option<String>,
        after: After,
    },
    /// `GET /api/plugins/available`, answered through
    /// [`PluginsPage::available_settled`].
    Available,
    /// The toggle's POST, answered through [`PluginsPage::toggle_settled`].
    Toggle {
        scope: Scope,
        cwd: String,
        plugin_id: String,
        enabled: bool,
    },
    /// `POST /api/plugins/reload?sessionId=`, answered through
    /// [`PluginsPage::reload_settled`].
    Reload { session_id: String },
    /// `/plugin install <ref>` to the session's chat, answered through
    /// [`PluginsPage::install_settled`].
    Install {
        session_id: String,
        text: String,
        origin: Origin,
    },
    /// The option edit's POST (`None`: a clear), answered through
    /// [`PluginsPage::option_settled`] with the same `form`.
    SetOption {
        scope: Scope,
        cwd: String,
        plugin_id: String,
        name: String,
        value: Option<Value>,
        form: u64,
    },
    /// A marketplace change's POST, answered through
    /// [`PluginsPage::marketplace_settled`] with the same target and mount.
    Marketplace {
        scope: Scope,
        cwd: String,
        op: Op,
        mount: u64,
    },
    /// Run [`PluginsPage::refresh_with`] with these after `ms`
    /// milliseconds (the install's `setTimeout`s).
    RefreshLater {
        ms: u64,
        cwd: String,
        session_id: Option<String>,
    },
    /// `<Link href="/">` (the header's "Chat").
    Navigate(String),
    /// A catalog row's homepage (`<a target="_blank">`).
    External(String),
}

/// The install form's status line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub ok: bool,
    pub msg: String,
}

/// The page's state (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct PluginsPage {
    cwd: String,
    /// The live session of the workspace (page.tsx:57).
    pub session_id: Option<String>,
    /// The session lookup's ticket: bumped by a new root
    /// ([`PluginsPage::set_cwd`]).
    lookup: u64,
    pub scope: Scope,
    pub toggle_error: Option<String>,
    /// The active scope's `parseError` the toggle error was last checked
    /// against (`toggleErrorCtx`, page.tsx:120).
    toggle_error_parse: Option<String>,
    // usePlugins' state.
    pub scopes: Vec<ScopeView>,
    /// CC 2.1.335 — plugin id → true/false decided by managed settings.
    pub managed_plugins: BTreeMap<String, bool>,
    pub installed: Vec<InstalledPlugin>,
    /// CC 2.1.349 — `installed` came from a live session's reload.
    pub installed_live: bool,
    pub installed_error: Option<String>,
    pub managed_not_read: Option<String>,
    pub plugin_errors: Vec<PluginLoadError>,
    pub available: Vec<AvailablePlugin>,
    pub available_loading: bool,
    /// CC 2.1.331 — why the Discover list failed to load, if it did.
    pub available_error: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
    // InstallSection's.
    pub draft: String,
    pub marketplace_source: String,
    pub submitting: bool,
    pub status: Option<Status>,
    /// "What can I install?" (`<details>`).
    pub help_open: bool,
    // AvailableSection's.
    pub query: String,
    pub category: Option<String>,
    pub installing: Option<String>,
    /// The expanded rows (`PluginRow`'s `open`, by row id).
    pub open: BTreeSet<String>,
    /// The open rows' options forms (`PluginOptionsForm`'s state, by row
    /// id).
    forms: BTreeMap<String, Form>,
    next_form: u64,
    /// The Marketplaces section (`None` while the active scope isn't
    /// listed: page.tsx:297).
    markets: Option<Markets>,
    next_market: u64,
    /// CC 2.1.330 — open confirmation dialog before removing a marketplace.
    pub confirm: Option<MarketConfirm>,
}

impl PluginsPage {
    /// The page mounted over `cwd` (the active workspace's root, `""` for
    /// none): the session lookup, the first list read and the catalog.
    pub fn mount(cwd: &str) -> (PluginsPage, Vec<Out>) {
        let mut page = PluginsPage {
            cwd: cwd.to_owned(),
            session_id: None,
            lookup: 1,
            scope: Scope::User,
            toggle_error: None,
            toggle_error_parse: None,
            scopes: Vec::new(),
            managed_plugins: BTreeMap::new(),
            installed: Vec::new(),
            installed_live: false,
            installed_error: None,
            managed_not_read: None,
            plugin_errors: Vec::new(),
            available: Vec::new(),
            available_loading: true,
            available_error: None,
            loading: true,
            error: None,
            draft: String::new(),
            marketplace_source: String::new(),
            submitting: false,
            status: None,
            help_open: false,
            query: String::new(),
            category: None,
            installing: None,
            open: BTreeSet::new(),
            forms: BTreeMap::new(),
            next_form: 0,
            markets: None,
            next_market: 0,
            confirm: None,
        };
        let mut outs = vec![Out::Sessions {
            ticket: page.lookup,
        }];
        outs.extend(page.refresh());
        outs.push(Out::Available);
        (page, outs)
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// `useActiveCwd()` changed under the mounted page: the active
    /// workspace's root moved (another client's save, another window's
    /// move), or another workspace became the active one, and the page
    /// stays, as the TS's does once `useWorkspaces`' re-read lands
    /// (U21p6i4). The toggle's error goes (`toggleErrorCtx`
    /// sees another cwd, page.tsx:117-124), and the `[cwd]` effects run
    /// again, in the page's order: the session lookup (page.tsx:62, an
    /// earlier one dropped) and `refresh` with the session it has
    /// (usePlugins.ts:44-77, "loading…"). A lookup that finds another
    /// session reads again ([`PluginsPage::sessions_settled`]). The scope,
    /// the catalog, the install form and the writes in flight stay. The same
    /// root does nothing.
    ///
    /// The rows, their forms, the Marketplaces section and its question go:
    /// they are the other root's (GF420).
    pub fn set_cwd(&mut self, cwd: &str) -> Vec<Out> {
        if self.cwd == cwd {
            return Vec::new();
        }
        self.cwd = cwd.to_owned();
        let mut outs = Vec::new();
        if !self.scope_available(self.scope) {
            outs.extend(self.set_scope(Scope::User));
        }
        self.scopes.clear();
        self.forms.clear();
        self.open.clear();
        self.toggle_error = None;
        self.reconcile_markets();
        self.lookup += 1;
        outs.push(Out::Sessions {
            ticket: self.lookup,
        });
        outs.extend(self.refresh());
        outs
    }

    // ---- reads ------------------------------------------------------------------

    /// `refresh()` (usePlugins.ts:44): "loading…", the error cleared, the
    /// read with the current session.
    pub fn refresh(&mut self) -> Vec<Out> {
        let (cwd, sid) = (self.cwd.clone(), self.session_id.clone());
        self.refresh_with(cwd, sid, After::Nothing)
    }

    /// A `refresh` closure made when the session was `session_id` (the
    /// install's timers hold the one of their render).
    pub fn refresh_with(
        &mut self,
        cwd: String,
        session_id: Option<String>,
        after: After,
    ) -> Vec<Out> {
        self.loading = true;
        self.error = None;
        vec![Out::List {
            cwd,
            session_id,
            after,
        }]
    }

    /// The sessions answered (page.tsx:66-78): the first of this cwd (any,
    /// with no workspace), or none. A new session re-reads the list. A
    /// lookup sent before the root moved is dropped (its `cancelled`).
    pub fn sessions_settled(
        &mut self,
        ticket: u64,
        reply: Result<Option<Vec<SessionRow>>, String>,
    ) -> Vec<Out> {
        if ticket != self.lookup {
            return Vec::new();
        }
        let id = match reply {
            Ok(mut rows) => {
                if let Some(rows) = &mut rows {
                    rows.sort_by_key(|r| claudius_core::last_chat::rank(r.id.as_deref()));
                }
                types::pick_session(rows.as_deref(), &self.cwd)
            }
            Err(_) => None,
        };
        if id == self.session_id {
            return Vec::new();
        }
        self.session_id = id;
        self.refresh()
    }

    /// A list read landed (usePlugins.ts:55-68). Its `after` runs once it
    /// settled, whatever it answered. `cwd` is the root it was sent over:
    /// the answer of a read for a root the page has left is dropped (the
    /// TS's `refresh` has no abort, so it would land), though its `finally`
    /// still ends "loading…" and its `after` runs, as the TS's
    /// `await refresh()` goes on (U21p6i4).
    pub fn list_settled(
        &mut self,
        cwd: &str,
        reply: Result<Listing, String>,
        after: After,
    ) -> Vec<Out> {
        if cwd == self.cwd {
            self.list_landed(reply);
        } else {
            self.loading = false;
        }
        match after {
            After::Nothing => {}
            After::Toggled => self.toggle_error = None,
            After::OptionSaved { plugin_id, form } => {
                if let Some(f) = self.forms.get_mut(&plugin_id)
                    && f.key == form
                {
                    f.error = None;
                }
            }
            After::MarketAdded { mount } => {
                if let Some(m) = self.markets.as_mut()
                    && m.mount == mount
                {
                    m.name.clear();
                    m.reference.clear();
                }
            }
            After::MarketRemoved { target, mount } => {
                self.clear_removing(target, mount);
            }
        }
        self.reconcile_toggle_error();
        self.reconcile_markets();
        Vec::new()
    }

    /// Clears the in-flight Remove guard for `target` on `mount`.
    fn clear_removing(&mut self, target: Target, mount: u64) {
        if let Some(m) = self.markets.as_mut()
            && m.mount == mount
        {
            match target {
                Target::RemoveExtra => m.removing_extra = None,
                Target::Policy(Policy::Strict) => m.removing_strict = false,
                Target::Policy(Policy::Blocked) => m.removing_blocked = false,
                Target::Add => {}
            }
        }
    }

    /// A list read of this root landed: its data, or its error.
    fn list_landed(&mut self, reply: Result<Listing, String>) {
        match reply {
            Ok(l) => {
                self.scopes = l.scopes;
                self.managed_plugins = l.managed_plugins;
                self.installed = l.installed;
                self.installed_live = l.installed_live;
                self.installed_error = l.installed_error;
                self.managed_not_read = l.managed_not_read;
                self.plugin_errors = l.plugin_errors;
                // A row that left the list unmounts (page.tsx:244-246),
                // dropping its `open` state and its options form.
                if !self.open.is_empty() {
                    let present: BTreeSet<String> = self.rows().into_iter().map(|r| r.id).collect();
                    self.open.retain(|id| present.contains(id));
                    self.forms.retain(|id, _| self.open.contains(id));
                }
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
        // A form whose open row's plugin lost its options unmounts.
        let gone: Vec<String> = self
            .forms
            .keys()
            .filter(|id| !self.has_options(id))
            .cloned()
            .collect();
        for id in gone {
            self.mount_form(&id);
        }
    }

    /// Refresh in the catalog's header (`refreshAvailable`,
    /// usePlugins.ts:78).
    pub fn refresh_available(&mut self) -> Vec<Out> {
        self.available_loading = true;
        vec![Out::Available]
    }

    /// The catalog answered (usePlugins.ts:91-112, CC 2.1.331): its plugins
    /// with `available_error` cleared, or `[]` keeping the error reason.
    pub fn available_settled(&mut self, reply: Result<Vec<AvailablePlugin>, String>) -> Vec<Out> {
        match reply {
            Ok(plugins) => {
                self.available = plugins;
                self.available_error = None;
            }
            Err(e) => {
                self.available.clear();
                self.available_error = Some(e);
            }
        }
        self.available_loading = false;
        Vec::new()
    }

    // ---- what the page shows ------------------------------------------------------

    /// `merged` (page.tsx:100-130).
    pub fn rows(&self) -> Vec<Row> {
        types::merged_with_managed(&self.installed, &self.scopes, &self.managed_plugins)
    }

    /// CC 2.1.335 — the org's managed-settings decision for `id`, if any.
    pub fn org_decision(&self, id: &str) -> Option<bool> {
        self.managed_plugins.get(id).copied()
    }

    /// CC 2.1.335 — derived row state given file scopes and org decision.
    pub fn row_state(&self, row: &Row) -> types::PluginRowState {
        types::plugin_row_state(
            self.enabled_here(&row.id),
            &row.enabled_in,
            self.org_decision(&row.id),
        )
    }

    /// The scope the tabs show (page.tsx:116).
    pub fn active(&self) -> Option<&ScopeView> {
        self.scope_view(self.scope)
    }

    pub fn scope_view(&self, scope: Scope) -> Option<&ScopeView> {
        self.scopes.iter().find(|s| s.scope == scope)
    }

    /// The user scope's parse error and path, where installs are recorded
    /// (page.tsx:126, :206).
    pub fn user_settings_error(&self) -> Option<(String, String)> {
        let u = self.scope_view(Scope::User)?;
        Some((u.path.clone(), u.parse_error.clone()?))
    }

    /// The installed heading (page.tsx:226).
    pub fn installed_heading(&self) -> String {
        if self.session_id.is_some() {
            "Installed plugins ".into()
        } else {
            "Installed plugins (open a session for live data)".into()
        }
    }

    /// The header's Reload `title` (page.tsx:155).
    pub fn reload_title(&self) -> &'static str {
        if self.session_id.is_some() {
            "Reload plugins from disk"
        } else {
            "Start a session to enable reload"
        }
    }

    /// The install button's `title` (page.tsx:378).
    pub fn install_title(&self) -> &'static str {
        if self.session_id.is_some() {
            "Install with Claude Code"
        } else {
            "Open a session first"
        }
    }

    /// A catalog Install's `title` (page.tsx:626).
    pub fn catalog_install_title(&self, r: &str) -> String {
        if self.session_id.is_some() {
            format!("Install {r}")
        } else {
            "Open a session first".into()
        }
    }

    /// `composedRef` (page.tsx:313).
    pub fn composed_ref(&self) -> String {
        types::composed_ref(&self.draft, &self.marketplace_source)
    }

    /// The ref warning (page.tsx:316, :393): `lintPluginRef(composedRef)`
    /// and "It will still send as typed.".
    pub fn ref_warning(&self) -> Option<String> {
        types::lint_plugin_ref(&self.composed_ref())
            .map(|m| format!("{m} It will still send as typed."))
    }

    /// The Install button's `disabled` (page.tsx:377), negated.
    pub fn can_install(&self) -> bool {
        self.session_id.is_some()
            && !claudius_agent::js::trim(&self.draft).is_empty()
            && !self.submitting
    }

    /// The catalog's categories (page.tsx:483).
    pub fn categories(&self) -> Vec<String> {
        types::categories(&self.available)
    }

    /// The catalog under the chip and the search (page.tsx:489).
    pub fn filtered(&self) -> Vec<&AvailablePlugin> {
        types::filter_available(&self.available, &self.query, self.category.as_deref())
    }

    /// The catalog's count line (page.tsx:540, CC 2.1.331).
    pub fn catalog_count(&self) -> String {
        if self.available_loading {
            "loading\u{2026}".into()
        } else if self.available_error.is_some() {
            "couldn't load".into()
        } else {
            format!("{} of {}", self.filtered().len(), self.available.len())
        }
    }

    /// CC 2.1.349 — refs the Available list treats as installed (hides Install).
    pub fn installed_refs(&self) -> BTreeSet<String> {
        types::installed_plugin_refs(
            self.installed_live,
            &self.installed,
            &self.scopes,
            &self.managed_plugins,
            &self.plugin_errors,
        )
    }

    /// Whether a catalog entry is treated as installed (page.tsx:619).
    pub fn is_installed_ref(&self, r: &str) -> bool {
        self.installed_refs().contains(r)
    }

    /// "enabled here" for a row (page.tsx:278).
    pub fn enabled_here(&self, id: &str) -> bool {
        self.active()
            .is_some_and(|s| s.state_of(id) == types::EnabledState::On)
    }

    /// The version-list note of a row (page.tsx:867): never shown when the
    /// org decides this plugin.
    pub fn version_note(&self, row: &Row) -> Option<types::VersionListNote> {
        if !self.row_state(row).allow_version_note {
            return None;
        }
        types::version_list_note(&row.version_list_in, &row.enabled_in, self.scope)
    }

    // ---- the options form ---------------------------------------------------------

    /// A new mount of a row's form: no error, fields to make anew.
    fn mount_form(&mut self, id: &str) {
        self.next_form += 1;
        self.forms.insert(
            id.to_owned(),
            Form {
                key: self.next_form,
                error: None,
            },
        );
    }

    /// The row's installed plugin (as `merged` picks it: the last installed
    /// entry of that id).
    fn installed_plugin(&self, id: &str) -> Option<&InstalledPlugin> {
        self.installed.iter().rev().find(|i| i.id() == id)
    }

    /// `offerableOptions(installed?.userConfig, installed?.hasCommandHooks, optionValues)`
    /// (page.tsx:868, CC 2.1.336).
    fn offered_options(&self, id: &str) -> Vec<ConfigOption> {
        let Some(inst) = self.installed_plugin(id) else {
            return Vec::new();
        };
        let values = self.option_values(id);
        options::offerable_options(
            options::parse_options(&inst.user_config),
            inst.has_command_hooks,
            Some(&values),
        )
    }

    /// `offeredOptions.length > 0` (page.tsx:995, CC 2.1.336) for the row of
    /// this id.
    fn has_options(&self, id: &str) -> bool {
        !self.offered_options(id).is_empty()
    }

    /// `readPluginOptions(active?.pluginConfigs, row.id)` (page.tsx:257).
    pub fn option_values(&self, id: &str) -> Map<String, Value> {
        self.active()
            .map(|s| options::read_plugin_options(&s.plugin_configs, id))
            .unwrap_or_default()
    }

    /// A row's mounted form (its error and mount).
    pub fn form(&self, id: &str) -> Option<&Form> {
        self.forms.get(id).filter(|_| self.has_options(id))
    }

    /// The options form of a row (page.tsx:995-1005): `None` for a closed
    /// row or a plugin without offerable `userConfig` options.
    pub fn options_form(&self, id: &str) -> Option<OptionsForm> {
        let form = self.form(id)?;
        let values = self.option_values(id);
        Some(OptionsForm {
            key: form.key,
            scope_tag: options::scope_tag(self.scope),
            error: form.error.clone(),
            rows: self
                .offered_options(id)
                .iter()
                .map(|o| OptionRow {
                    name: o.name.clone(),
                    label: o.label().to_owned(),
                    description: o.description().map(str::to_owned),
                    control: options::control(o, &values),
                })
                .collect(),
        })
    }

    /// The offered option `name` of a row's plugin and what it draws.
    fn option(&self, id: &str, name: &str) -> Option<(ConfigOption, Control)> {
        let o = self
            .offered_options(id)
            .into_iter()
            .find(|o| o.name == name)?;
        let control = options::control(&o, &self.option_values(id));
        Some((o, control))
    }

    /// `setOption(name, value)` (page.tsx:928) into
    /// `plugins.setPluginOption(scope, row.id, name, value)`.
    fn send_option(&mut self, id: &str, name: &str, value: Option<Value>) -> Vec<Out> {
        let Some(form) = self.form(id).map(|f| f.key) else {
            return Vec::new();
        };
        vec![Out::SetOption {
            scope: self.scope,
            cwd: self.cwd.clone(),
            plugin_id: id.to_owned(),
            name: name.to_owned(),
            value,
            form,
        }]
    }

    /// A boolean option's checkbox (page.tsx:976): the other state.
    pub fn toggle_option(&mut self, id: &str, name: &str) -> Vec<Out> {
        match self.option(id, name) {
            Some((_, Control::Checkbox { checked })) => {
                self.send_option(id, name, Some(options::checkbox_value(checked)))
            }
            _ => Vec::new(),
        }
    }

    /// An enum option's select (page.tsx:985): the option at `index` of
    /// "(default)" and the choices; the one already shown changes nothing.
    pub fn pick_option(&mut self, id: &str, name: &str, index: usize) -> Vec<Out> {
        match self.option(id, name) {
            Some((o, Control::Select { labels, selected }))
                if index != selected && index < labels.len() =>
            {
                self.send_option(id, name, options::select_value(&o, index))
            }
            _ => Vec::new(),
        }
    }

    /// A number, array or text option's field lost focus with `text` in it
    /// (page.tsx:1115-1166, CC 2.1.334): skips the write when the text
    /// matches the current value so untouched fields (including list options)
    /// are preserved without writing.
    pub fn blur_option(&mut self, id: &str, name: &str, text: &str) -> Vec<Out> {
        match self.option(id, name) {
            Some((_, Control::Number { text: current })) => {
                if text == current {
                    return Vec::new();
                }
                self.send_option(id, name, options::number_value(text))
            }
            Some((_, Control::Array { text: current })) => {
                if text == current {
                    return Vec::new();
                }
                self.send_option(id, name, options::parse_array_option_input(text))
            }
            Some((_, Control::Text { text: current })) => {
                if text == current {
                    return Vec::new();
                }
                self.send_option(id, name, options::text_value(text))
            }
            _ => Vec::new(),
        }
    }

    /// An option edit answered (usePlugins.ts:203-208, page.tsx:1042-1043):
    /// ok re-reads, then clears the form's error; a refusal is the form's
    /// error, when the form that sent it is still mounted.
    pub fn option_settled(&mut self, plugin_id: &str, form: u64, reply: Reply) -> Vec<Out> {
        match reply {
            Reply::Ok => {
                let (cwd, sid) = (self.cwd.clone(), self.session_id.clone());
                self.refresh_with(
                    cwd,
                    sid,
                    After::OptionSaved {
                        plugin_id: plugin_id.to_owned(),
                        form,
                    },
                )
            }
            Reply::Failed(e) | Reply::Conflict(e) | Reply::Rejected(e) => {
                if let Some(f) = self.forms.get_mut(plugin_id)
                    && f.key == form
                {
                    f.error = Some(e);
                }
                Vec::new()
            }
        }
    }

    // ---- the Marketplaces section -------------------------------------------------

    /// `{active && <MarketplacesSection … />}` (page.tsx:265): the section
    /// mounts with the active scope's row and unmounts without it, which
    /// drops what was typed and its errors.
    fn reconcile_markets(&mut self) {
        match (self.active().is_some(), self.markets.is_some()) {
            (true, false) => {
                self.next_market += 1;
                self.markets = Some(Markets {
                    mount: self.next_market,
                    ..Markets::default()
                });
            }
            (false, true) => {
                self.markets = None;
                self.confirm = None;
            }
            _ => {}
        }
    }

    /// The mounted section's state.
    pub fn markets(&self) -> Option<&Markets> {
        self.markets.as_ref()
    }

    /// The active scope's `extraKnownMarketplaces` views (page.tsx:268).
    pub fn extra_marketplaces(&self) -> Vec<ExtraView> {
        self.active()
            .map(|s| {
                s.extra_known_marketplaces
                    .iter()
                    .map(ExtraView::from_json)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The active scope's allowed or blocked views (page.tsx:269-270).
    pub fn policy_marketplaces(&self, list: Policy) -> Vec<SourceView> {
        self.active()
            .map(|s| {
                let views = match list {
                    Policy::Strict => &s.strict_known_marketplaces,
                    Policy::Blocked => &s.blocked_marketplaces,
                };
                views.iter().map(SourceView::from_json).collect()
            })
            .unwrap_or_default()
    }

    /// `active.legacyExtra` (page.tsx:271): the legacy line stands for the
    /// add form.
    pub fn legacy_extra(&self) -> bool {
        self.active().is_some_and(|s| s.legacy_extra)
    }

    /// `nameLint` (page.tsx:1142), over the source being typed.
    pub fn market_name_lint(&self) -> Option<String> {
        let m = self.markets.as_ref()?;
        marketplaces::name_lint(&m.name, m.kind, &m.reference)
    }

    /// The line under the form (page.tsx:1242): the last refusal, else the
    /// ref lint.
    pub fn market_ref_warning(&self) -> Option<String> {
        let m = self.markets.as_ref()?;
        marketplaces::ref_warning(m.error.as_deref(), m.kind, &m.reference)
    }

    /// The add button's `disabled` (page.tsx:1224), negated.
    pub fn can_add_market(&self) -> bool {
        self.markets
            .as_ref()
            .is_some_and(|m| marketplaces::can_add(&m.name, m.kind, &m.reference))
    }

    /// Whether the add-marketplace note shows (page.tsx:1255).
    pub fn market_trust_note(&self) -> bool {
        self.markets
            .as_ref()
            .is_some_and(|m| marketplaces::shows_trust_note(self.legacy_extra(), &m.reference))
    }

    /// A policy list's error (page.tsx:1304).
    pub fn policy_error(&self, list: Policy) -> Option<&str> {
        let m = self.markets.as_ref()?;
        match list {
            Policy::Strict => m.strict_error.as_deref(),
            Policy::Blocked => m.blocked_error.as_deref(),
        }
    }

    pub fn set_market_name(&mut self, text: &str) {
        if let Some(m) = self.markets.as_mut() {
            m.name = text.to_owned();
        }
    }

    pub fn set_market_ref(&mut self, text: &str) {
        if let Some(m) = self.markets.as_mut() {
            m.reference = text.to_owned();
        }
    }

    /// The `<select>`'s `onChange` (page.tsx:1209): the option at `index`.
    pub fn pick_market_kind(&mut self, index: usize) {
        if let (Some(m), Some(kind)) = (self.markets.as_mut(), Kind::ALL.get(index)) {
            m.kind = *kind;
        }
    }

    /// A marketplace POST for the active scope (usePlugins.ts:128-134).
    fn send_market(&self, op: Op, mount: u64) -> Vec<Out> {
        vec![Out::Marketplace {
            scope: self.scope,
            cwd: self.cwd.clone(),
            op,
            mount,
        }]
    }

    /// The add form's submit (page.tsx:1192-1196, :1144-1146): nothing
    /// while the button is disabled (Enter doesn't get past it) or while
    /// the legacy line stands for the form; else the error cleared and
    /// `add-extra` with the name as typed.
    pub fn submit_marketplace(&mut self) -> Vec<Out> {
        if self.legacy_extra() || !self.can_add_market() {
            return Vec::new();
        }
        let Some(m) = self.markets.as_mut() else {
            return Vec::new();
        };
        m.error = None;
        let op = Op::AddExtra {
            name: m.name.clone(),
            source: marketplaces::draft_source(m.kind, &m.reference),
        };
        let mount = m.mount;
        self.send_market(op, mount)
    }

    /// Whether an extra marketplace removal is currently in flight (CC 2.1.330).
    pub fn is_removing_extra(&self) -> bool {
        self.markets
            .as_ref()
            .is_some_and(|m| m.removing_extra.is_some())
    }

    /// Whether a policy removal is currently in flight for `list` (CC 2.1.330).
    pub fn is_removing_policy(&self, list: Policy) -> bool {
        self.markets.as_ref().is_some_and(|m| match list {
            Policy::Strict => m.removing_strict,
            Policy::Blocked => m.removing_blocked,
        })
    }

    /// An extra row's Remove (page.tsx:1334-1349, CC 2.1.330): asks `confirm()`
    /// first, and ignores clicks while a removal is in flight.
    pub fn remove_extra_marketplace(&mut self, name: &str) -> Vec<Out> {
        let Some(m) = self.markets.as_ref() else {
            return Vec::new();
        };
        if m.removing_extra.is_some() {
            return Vec::new();
        }
        let mount = m.mount;
        let label = self
            .extra_marketplaces()
            .into_iter()
            .find(|e| e.name == name)
            .map(|e| e.source.label)
            .unwrap_or_default();
        self.confirm = Some(MarketConfirm {
            message: marketplaces::confirm_remove_extra(name, &label),
            scope: self.scope,
            cwd: self.cwd.clone(),
            action: PendingRemove::Extra {
                name: name.to_owned(),
                mount,
            },
        });
        Vec::new()
    }

    /// A policy row's Remove (page.tsx:1471-1482, CC 2.1.330): asks `confirm()`
    /// first, snapshots the redacted entry for `expected`, and ignores clicks
    /// while a removal on that list is in flight.
    pub fn remove_policy_marketplace(&mut self, list: Policy, index: usize) -> Vec<Out> {
        let Some(m) = self.markets.as_ref() else {
            return Vec::new();
        };
        if match list {
            Policy::Strict => m.removing_strict,
            Policy::Blocked => m.removing_blocked,
        } {
            return Vec::new();
        }
        let mount = m.mount;
        let Some(entry) = self.policy_marketplaces(list).into_iter().nth(index) else {
            return Vec::new();
        };
        self.confirm = Some(MarketConfirm {
            message: marketplaces::confirm_remove_policy(list, &entry),
            scope: self.scope,
            cwd: self.cwd.clone(),
            action: PendingRemove::Policy {
                list,
                index,
                expected: entry,
                mount,
            },
        });
        Vec::new()
    }

    /// The marketplace Remove `confirm()`'s answer (CC 2.1.330).
    pub fn answer_remove(&mut self, ok: bool) -> Vec<Out> {
        let Some(c) = self.confirm.take() else {
            return Vec::new();
        };
        if !ok {
            return Vec::new();
        }
        let Some(m) = self.markets.as_mut() else {
            return Vec::new();
        };
        match c.action {
            PendingRemove::Extra { name, mount } => {
                if m.mount != mount || m.removing_extra.is_some() {
                    return Vec::new();
                }
                m.error = None;
                m.removing_extra = Some(name.clone());
                vec![Out::Marketplace {
                    scope: c.scope,
                    cwd: c.cwd,
                    op: Op::RemoveExtra { name },
                    mount,
                }]
            }
            PendingRemove::Policy {
                list,
                index,
                expected,
                mount,
            } => {
                if m.mount != mount {
                    return Vec::new();
                }
                let busy = match list {
                    Policy::Strict => &mut m.removing_strict,
                    Policy::Blocked => &mut m.removing_blocked,
                };
                if *busy {
                    return Vec::new();
                }
                *busy = true;
                match list {
                    Policy::Strict => m.strict_error = None,
                    Policy::Blocked => m.blocked_error = None,
                }
                vec![Out::Marketplace {
                    scope: c.scope,
                    cwd: c.cwd,
                    op: Op::RemovePolicy {
                        list,
                        index,
                        expected,
                    },
                    mount,
                }]
            }
        }
    }

    /// A marketplace change answered (usePlugins.ts:154-163, CC 2.1.330):
    /// ok re-reads (clearing add fields or the remove guard once settled);
    /// 409 Conflict shows the error AND reloads the list (clearing the guard
    /// once settled); other refusals show the error and clear the guard now.
    pub fn marketplace_settled(&mut self, target: Target, mount: u64, reply: Reply) -> Vec<Out> {
        match reply {
            Reply::Ok => {
                let (cwd, sid) = (self.cwd.clone(), self.session_id.clone());
                let after = match target {
                    Target::Add => After::MarketAdded { mount },
                    Target::RemoveExtra | Target::Policy(_) => {
                        After::MarketRemoved { target, mount }
                    }
                };
                self.refresh_with(cwd, sid, after)
            }
            Reply::Conflict(e) => {
                if let Some(m) = self.markets.as_mut()
                    && m.mount == mount
                {
                    match target {
                        Target::Add | Target::RemoveExtra => m.error = Some(e),
                        Target::Policy(Policy::Strict) => m.strict_error = Some(e),
                        Target::Policy(Policy::Blocked) => m.blocked_error = Some(e),
                    }
                }
                let (cwd, sid) = (self.cwd.clone(), self.session_id.clone());
                self.refresh_with(cwd, sid, After::MarketRemoved { target, mount })
            }
            Reply::Failed(e) => {
                if let Some(m) = self.markets.as_mut()
                    && m.mount == mount
                {
                    match target {
                        Target::Add | Target::RemoveExtra => m.error = Some(e),
                        Target::Policy(Policy::Strict) => m.strict_error = Some(e),
                        Target::Policy(Policy::Blocked) => m.blocked_error = Some(e),
                    }
                }
                self.clear_removing(target, mount);
                Vec::new()
            }
            Reply::Rejected(_) => {
                self.clear_removing(target, mount);
                Vec::new()
            }
        }
    }

    // ---- actions ------------------------------------------------------------------

    /// A scope tab (page.tsx:169): the scope, the toggle error cleared.
    /// Another scope remounts every options form (`key={scope}`,
    /// page.tsx:890).
    ///
    /// Project and Local need a workspace ([`Self::scope_available`]).
    pub fn set_scope(&mut self, scope: Scope) -> Vec<Out> {
        if !self.scope_available(scope) {
            return Vec::new();
        }
        if self.scope != scope {
            let ids: Vec<String> = self.forms.keys().cloned().collect();
            for id in ids {
                self.mount_form(&id);
            }
        }
        self.scope = scope;
        self.toggle_error = None;
        self.reconcile_toggle_error();
        self.reconcile_markets();
        Vec::new()
    }

    /// Whether `scope` can be shown and written: with no workspace the
    /// server would take its own process's folder for the project (GF362).
    pub fn scope_available(&self, scope: Scope) -> bool {
        scope == Scope::User || !self.cwd.is_empty()
    }

    /// `toggleErrorCtx` (page.tsx:120-124): once the active scope's
    /// `parseError` changes, a cleared one drops the toggle error.
    fn reconcile_toggle_error(&mut self) {
        let parse = self.active().and_then(|s| s.parse_error.clone());
        if parse != self.toggle_error_parse {
            if parse.is_none() {
                self.toggle_error = None;
            }
            self.toggle_error_parse = parse;
        }
    }

    /// A row's "enabled here" box (page.tsx:948): the other state, in the
    /// active scope. Locked (no-op) when managed settings decide this plugin.
    pub fn toggle(&mut self, id: &str) -> Vec<Out> {
        if self.org_decision(id).is_some() {
            return Vec::new();
        }
        let enabled = !self.enabled_here(id);
        vec![Out::Toggle {
            scope: self.scope,
            cwd: self.cwd.clone(),
            plugin_id: id.to_owned(),
            enabled,
        }]
    }

    /// A toggle answered (page.tsx:285-286, usePlugins.ts:133-138).
    pub fn toggle_settled(&mut self, reply: Reply) -> Vec<Out> {
        match reply {
            Reply::Ok => {
                let (cwd, sid) = (self.cwd.clone(), self.session_id.clone());
                self.refresh_with(cwd, sid, After::Toggled)
            }
            Reply::Failed(e) | Reply::Conflict(e) | Reply::Rejected(e) => {
                self.toggle_error = Some(e);
                Vec::new()
            }
        }
    }

    /// The header's Reload (usePlugins.ts:188): only with a session.
    pub fn reload(&mut self) -> Vec<Out> {
        match &self.session_id {
            Some(id) => vec![Out::Reload {
                session_id: id.clone(),
            }],
            None => Vec::new(),
        }
    }

    /// Reload answered: ok re-reads.
    pub fn reload_settled(&mut self, reply: Result<bool, String>) -> Vec<Out> {
        if reply == Ok(true) {
            self.refresh()
        } else {
            Vec::new()
        }
    }

    /// A row's header click: open / close its details (and mount / unmount
    /// its options form).
    pub fn toggle_open(&mut self, id: &str) {
        if self.open.remove(id) {
            self.forms.remove(id);
        } else {
            self.open.insert(id.to_owned());
            self.mount_form(id);
        }
    }

    pub fn set_draft(&mut self, text: &str) {
        self.draft = text.to_owned();
    }

    pub fn set_marketplace_source(&mut self, text: &str) {
        self.marketplace_source = text.to_owned();
    }

    pub fn set_query(&mut self, text: &str) {
        self.query = text.to_owned();
    }

    /// "What can I install?".
    pub fn toggle_help(&mut self) {
        self.help_open = !self.help_open;
    }

    /// A category chip (page.tsx:538): the same chip again is "all".
    pub fn pick_category(&mut self, c: Option<&str>) {
        self.category = match c {
            Some(c) if self.category.as_deref() != Some(c) => Some(c.to_owned()),
            _ => None,
        };
    }

    /// `install(ref)` (usePlugins.ts:209): `None` without a session, which
    /// answers `NO_SESSION_ERROR` at once.
    fn send_install(&mut self, r: &str, origin: Origin) -> Vec<Out> {
        match self.session_id.clone() {
            Some(session_id) => vec![Out::Install {
                session_id,
                text: types::install_text(r),
                origin,
            }],
            None => self.install_settled(origin, Reply::Failed(types::NO_SESSION_ERROR.into())),
        }
    }

    /// The install form's submit (page.tsx:338-356).
    pub fn submit_install(&mut self) -> Vec<Out> {
        if !self.can_install() {
            return Vec::new();
        }
        let v = self.composed_ref();
        if v.is_empty() {
            return Vec::new();
        }
        self.submitting = true;
        self.status = None;
        self.send_install(&v.clone(), Origin::Form { composed: v })
    }

    /// A catalog row's Install (page.tsx:621-625).
    pub fn install_from_catalog(&mut self, r: &str) -> Vec<Out> {
        if self.session_id.is_none() || self.installing.as_deref() == Some(r) {
            return Vec::new();
        }
        self.installing = Some(r.to_owned());
        self.send_install(r, Origin::Catalog)
    }

    /// An install answered: an ok one schedules the list's re-reads
    /// (usePlugins.ts:223-230); the form shows its line, a catalog row
    /// drops "Sending…".
    pub fn install_settled(&mut self, origin: Origin, reply: Reply) -> Vec<Out> {
        // A lost connection too: the TS keeps the button busy (GF764).
        let error = match &reply {
            Reply::Ok => None,
            Reply::Failed(e) | Reply::Conflict(e) | Reply::Rejected(e) => Some(e.clone()),
        };
        let mut outs = Vec::new();
        if reply == Reply::Ok {
            for ms in types::INSTALL_REFRESH_DELAYS_MS {
                outs.push(Out::RefreshLater {
                    ms,
                    cwd: self.cwd.clone(),
                    session_id: self.session_id.clone(),
                });
            }
        }
        match origin {
            Origin::Form { composed } => {
                self.submitting = false;
                match error {
                    None => {
                        self.status = Some(Status {
                            ok: true,
                            msg: types::sent_message(&composed),
                        });
                        // Another one typed meanwhile stays.
                        if self.composed_ref() == composed {
                            self.draft.clear();
                            self.marketplace_source.clear();
                        }
                    }
                    Some(msg) => self.status = Some(Status { ok: false, msg }),
                }
            }
            Origin::Catalog => {
                let row = self.installing.take().unwrap_or_default();
                if let Some(e) = error {
                    let msg = format!("{row}: {e}");
                    self.status = Some(Status { ok: false, msg });
                }
            }
        }
        outs
    }

    /// The header's "Chat" (`<Link href="/">`).
    pub fn chat_link(&mut self) -> Vec<Out> {
        vec![Out::Navigate("/".into())]
    }

    /// A catalog row's homepage link.
    pub fn open_homepage(&mut self, url: &str) -> Vec<Out> {
        vec![Out::External(url.to_owned())]
    }
}
