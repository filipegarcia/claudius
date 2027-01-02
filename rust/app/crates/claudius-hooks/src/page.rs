//! [`HooksPage`]: `app/[workspaceId]/hooks/page.tsx` and its `useHooks`
//! (`lib/client/useHooks.ts`) as a model without GPUI. Each action returns
//! the [`Out`]s to carry out (the requests, a navigation); each reply comes
//! back through its `*_settled` method.
//!
//! The page's rules, as the TS runs them:
//! - mounting reads the three scopes (useHooks.ts:19); so does Refresh,
//!   which shows "loading…" again (`refresh`, :44); the error is cleared
//!   only by a read that lands, and kept (with the old scopes) by one that
//!   fails. A newer read aborts the one in flight: only the latest reply
//!   counts (the effect's `AbortController`);
//! - a new root under the page (the workspace's `rootPath` moved, U21p6i2)
//!   reads the scopes again for it, and that is all (the effect's `[cwd]`,
//!   :42): no "loading…", and the search, the scope, the rows, the form and
//!   the confirm stay. Writes go to the root shown when they are made: a
//!   remove to the one its `confirm()` was asked over;
//! - the page shows one settings scope (`useState("project")`); the header
//!   toggle snaps it into the toggle's side (`setIaScopeWithSnap`,
//!   page.tsx:55): `account` is the user scope, `workspace` keeps project
//!   or local, and turns user into project;
//! - the header counts every scope's groups, of every key (page.tsx:75);
//!   each scope button counts its own (:150);
//! - the events are listed by category in `CATEGORY_ORDER`, each in
//!   `HOOK_EVENTS` order; the search (trimmed, lower-cased) keeps a
//!   category whose label matches whole, else the events whose
//!   `name description` matches, and drops emptied categories (:85-93);
//! - an event row is open from its mount when it had groups then
//!   (`useState(groups.length > 0)`, :237): the rows mount with the page,
//!   before the first read lands, so they start closed; a row the search
//!   hid mounts again when it shows. A scope switch keeps them;
//! - Add toggles the form; a remove asks `confirm()` first; the
//!   `disableAllHooks` box posts the opposite of the shown scope's flag.
//!   Each write re-reads when it answers ok and otherwise shows nothing; an
//!   add that answers ok also closes the form (:186).

use std::collections::BTreeMap;

use serde_json::Value;

use crate::data::Reply;
use crate::form::{AddForm, Stop, Texts};
use crate::types::{
    self, HOOK_EVENTS, HookCategory, HookEventSpec, IaScope, ScopedHooks, SettingsScope,
};

/// The remove `confirm()`: the row's event and group index, and the scope
/// and root shown when it was asked. The browser's `confirm()` blocks the
/// page, so no new root can land before the `DELETE` it answers is sent
/// (page.tsx:277, useHooks.ts:62-73): it goes to the root it was asked over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub message: String,
    pub scope: SettingsScope,
    pub cwd: String,
    pub event: &'static str,
    pub index: usize,
    /// The group that was asked about.
    pub group: Option<Value>,
}

/// What the page asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/hooks?cwd=`, answered through [`HooksPage::list_settled`]
    /// with `read`.
    List { cwd: String, read: u64 },
    /// `POST /api/hooks {scope, cwd, event, group}`, answered through
    /// [`HooksPage::add_settled`] with `form`.
    Add {
        form: u64,
        scope: SettingsScope,
        cwd: String,
        event: &'static str,
        group: serde_json::Value,
    },
    /// `DELETE /api/hooks {scope, cwd, event, index}`, answered through
    /// [`HooksPage::write_settled`].
    Remove {
        scope: SettingsScope,
        cwd: String,
        event: &'static str,
        index: usize,
        group: Option<Value>,
    },
    /// `POST /api/hooks/disabled {scope, cwd, disabled}`, answered through
    /// [`HooksPage::write_settled`].
    SetDisabled {
        scope: SettingsScope,
        cwd: String,
        disabled: bool,
    },
    /// `<Link href="/">` (the header's "Chat").
    Navigate(String),
}

/// One listed category (page.tsx:86-93).
#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    pub category: HookCategory,
    /// Its events under the search.
    pub visible: Vec<&'static HookEventSpec>,
}

/// The page's state (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct HooksPage {
    cwd: String,
    /// `useState<SettingsScope>("project")`.
    pub scope: SettingsScope,
    pub ia_scope: IaScope,
    pub query: String,
    pub scopes: Vec<ScopedHooks>,
    /// `useState(true)`.
    pub loading: bool,
    pub error: Option<String>,
    /// The latest read's id (an older reply was aborted).
    read: u64,
    /// The mounted event rows' `open`.
    open: BTreeMap<&'static str, bool>,
    /// The add form (`showAdd`).
    pub form: Option<AddForm>,
    form_generation: u64,
    pub confirm: Option<Confirm>,
}

impl HooksPage {
    /// The page mounted over `cwd` (the active workspace's root, `""` for
    /// none), and its first read.
    pub fn mount(cwd: &str) -> (HooksPage, Vec<Out>) {
        let mut page = HooksPage {
            cwd: cwd.to_owned(),
            scope: SettingsScope::Project,
            ia_scope: IaScope::Workspace,
            query: String::new(),
            scopes: Vec::new(),
            loading: true,
            error: None,
            read: 0,
            open: BTreeMap::new(),
            form: None,
            form_generation: 0,
            confirm: None,
        };
        page.mount_rows();
        let outs = page.fetch();
        (page, outs)
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// `useActiveCwd()` changed under the mounted page: the workspace's
    /// root moved (another client's save, another window's move), and the
    /// page stays, as the TS's does once `useWorkspaces`' re-read lands
    /// (U21p6i2). `useHooks`' effect runs again for the new root
    /// (useHooks.ts:19-42): a new read, the one in flight aborted, and no
    /// "loading…" (only `refresh` sets it). The scopes shown, the error, the
    /// search, the rows, the form and the confirm stay until it lands; a
    /// write in flight still re-reads when it answers ok. The same root does
    /// nothing.
    pub fn set_cwd(&mut self, cwd: &str) -> Vec<Out> {
        if self.cwd == cwd {
            return Vec::new();
        }
        self.cwd = cwd.to_owned();
        self.fetch()
    }

    /// The effect's fetch: a new read (aborting the one in flight).
    fn fetch(&mut self) -> Vec<Out> {
        self.read += 1;
        vec![Out::List {
            cwd: self.cwd.clone(),
            read: self.read,
        }]
    }

    /// `refresh()` (useHooks.ts:44): "loading…" and a new read.
    pub fn refresh(&mut self) -> Vec<Out> {
        self.loading = true;
        self.fetch()
    }

    /// A read landed (useHooks.ts:28-39); an aborted one is dropped.
    pub fn list_settled(&mut self, read: u64, reply: Result<Vec<ScopedHooks>, String>) -> Vec<Out> {
        if read != self.read {
            return Vec::new();
        }
        match reply {
            Ok(scopes) => {
                self.scopes = scopes;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
        Vec::new()
    }

    /// `setIaScopeWithSnap(next)` (page.tsx:55).
    pub fn set_ia_scope(&mut self, next: IaScope) {
        self.ia_scope = next;
        if next == IaScope::Account {
            self.scope = SettingsScope::User;
        } else if self.scope == SettingsScope::User {
            self.scope = SettingsScope::Project;
        }
    }

    /// A scope button (page.tsx:154).
    pub fn set_scope(&mut self, scope: SettingsScope) {
        self.scope = scope;
    }

    /// The search field's `onChange`.
    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_owned();
        self.mount_rows();
    }

    /// `query.trim().toLowerCase()` (page.tsx:85).
    pub fn q(&self) -> String {
        claudius_agent::js::trim(&self.query).to_lowercase()
    }

    /// `active` (page.tsx:62): the shown scope's listing.
    pub fn active(&self) -> Option<&ScopedHooks> {
        self.scopes.iter().find(|s| s.scope == self.scope)
    }

    /// A scope's listing.
    pub fn scoped(&self, scope: SettingsScope) -> Option<&ScopedHooks> {
        self.scopes.iter().find(|s| s.scope == scope)
    }

    /// `totalConfigured` (page.tsx:75): every scope's groups.
    pub fn total_configured(&self) -> usize {
        self.scopes.iter().map(ScopedHooks::total).sum()
    }

    /// A scope button's count (page.tsx:150).
    pub fn scope_total(&self, scope: SettingsScope) -> usize {
        self.scoped(scope).map_or(0, ScopedHooks::total)
    }

    /// The event's `groups.length` in the shown scope.
    pub fn count(&self, event: &str) -> usize {
        self.active().map_or(0, |s| s.count(event))
    }

    /// The event's groups in the shown scope (the expanded row's list).
    pub fn groups(&self, event: &str) -> &[serde_json::Value] {
        self.active().map_or(&[], |s| s.groups(event))
    }

    /// `filteredCategories` (page.tsx:86).
    pub fn categories(&self) -> Vec<Category> {
        let q = self.q();
        HookCategory::ORDER
            .iter()
            .map(|&category| {
                let items = HOOK_EVENTS.iter().filter(|s| s.category == category);
                let cat_match = q.is_empty() || category.label().to_lowercase().contains(&q);
                let visible = if cat_match {
                    items.collect()
                } else {
                    items
                        .filter(|s| {
                            format!("{} {}", s.name, s.description)
                                .to_lowercase()
                                .contains(&q)
                        })
                        .collect()
                };
                Category { category, visible }
            })
            .filter(|c| !c.visible.is_empty())
            .collect()
    }

    /// `noHookMatches` (page.tsx:94).
    pub fn no_matches(&self) -> bool {
        !self.q().is_empty() && self.categories().is_empty()
    }

    /// The rows the search shows mount (open when they have groups now);
    /// the ones it hides unmount.
    fn mount_rows(&mut self) {
        let shown: Vec<&'static str> = self
            .categories()
            .iter()
            .flat_map(|c| c.visible.iter().map(|s| s.name))
            .collect();
        let mut open = BTreeMap::new();
        for name in shown {
            let was = self.open.get(name).copied();
            open.insert(name, was.unwrap_or_else(|| self.count(name) > 0));
        }
        self.open = open;
    }

    /// Whether the event's row is open.
    pub fn is_open(&self, event: &str) -> bool {
        self.open.get(event).copied().unwrap_or(false)
    }

    /// A row's header click (page.tsx:247).
    pub fn toggle_row(&mut self, event: &str) {
        if let Some(o) = self.open.get_mut(event) {
            *o = !*o;
        }
    }

    /// `dim` (page.tsx:238): `!emphasize && groups.length === 0`, which
    /// is a row without groups.
    pub fn dim(&self, event: &str) -> bool {
        self.count(event) == 0
    }

    /// The header's Add (page.tsx:140): the form opens, or closes.
    pub fn toggle_add(&mut self) {
        if self.form.take().is_none() {
            self.form_generation += 1;
            self.form = Some(AddForm::new(self.form_generation));
        }
    }

    /// The form's Cancel.
    pub fn cancel_add(&mut self) {
        self.form = None;
    }

    /// Runs `f` on the open form.
    pub fn with_form(&mut self, f: impl FnOnce(&mut AddForm)) {
        if let Some(form) = self.form.as_mut() {
            f(form);
        }
    }

    /// The form's Save, or Enter in one of its one-line fields: nothing
    /// while it saves (the button is disabled, so implicit submission is
    /// off); the browser's timeout check; then `submit()`.
    pub fn submit(&mut self, texts: &Texts) -> Vec<Out> {
        let (scope, cwd) = (self.scope, self.cwd.clone());
        let Some(form) = self.form.as_mut() else {
            return Vec::new();
        };
        if form.submitting {
            return Vec::new();
        }
        form.open_select = None;
        match form.validate(texts) {
            Err(Stop::Validity(msg)) => {
                form.validity = Some(msg);
                Vec::new()
            }
            Err(Stop::Error(e)) => {
                form.validity = None;
                form.error = Some(e);
                Vec::new()
            }
            Ok((event, group)) => {
                form.validity = None;
                form.error = None;
                form.submitting = true;
                vec![Out::Add {
                    form: form.generation,
                    scope,
                    cwd,
                    event,
                    group,
                }]
            }
        }
    }

    /// The `POST` answered (page.tsx:185-188, :520-525): ok re-reads and
    /// closes whatever form is open; else the form that sent it is enabled
    /// again.
    pub fn add_settled(&mut self, form: u64, reply: Reply) -> Vec<Out> {
        if reply == Reply::Ok {
            self.form = None;
            return self.refresh();
        }
        if let Some(f) = self.form.as_mut().filter(|f| f.generation == form) {
            f.submitting = false;
        }
        Vec::new()
    }

    /// A group's trash button (page.tsx:277): the `confirm()`.
    pub fn ask_remove(&mut self, event: &'static str, index: usize) {
        let group = self.active().and_then(|s| s.groups(event).get(index));
        let group = group.cloned();
        self.confirm = Some(Confirm {
            message: types::remove_message(event, group.as_ref()),
            scope: self.scope,
            cwd: self.cwd.clone(),
            event,
            index,
            group,
        });
    }

    /// The `confirm()`'s answer.
    pub fn answer_remove(&mut self, ok: bool) -> Vec<Out> {
        let Some(c) = self.confirm.take() else {
            return Vec::new();
        };
        if !ok {
            return Vec::new();
        }
        vec![Out::Remove {
            scope: c.scope,
            cwd: c.cwd,
            event: c.event,
            index: c.index,
            group: c.group,
        }]
    }

    /// The other scopes that set `disableAllHooks`, for a note beside the
    /// shown scope's box.
    pub fn disabled_elsewhere(&self) -> Option<String> {
        let all = [IaScope::Account, IaScope::Workspace].map(IaScope::tabs);
        let others = all.iter().copied().flatten().filter(|s| **s != self.scope);
        let on: Vec<&str> = others
            .filter(|s| self.scoped(**s).is_some_and(|sc| sc.disable_all_hooks))
            .map(|s| s.label())
            .collect();
        (!on.is_empty()).then(|| format!("also set in {}", on.join(" and ")))
    }

    /// The `disableAllHooks` box (page.tsx:171): the opposite of what it
    /// shows, for the shown scope.
    pub fn toggle_disabled(&mut self) -> Vec<Out> {
        let checked = self.active().is_some_and(|s| s.disable_all_hooks);
        vec![Out::SetDisabled {
            scope: self.scope,
            cwd: self.cwd.clone(),
            disabled: !checked,
        }]
    }

    /// A `DELETE` or the `disabled` `POST` answered: ok re-reads, and so does
    /// 409 (the list isn't what the file holds any more).
    pub fn write_settled(&mut self, reply: Reply) -> Vec<Out> {
        if matches!(reply, Reply::Ok | Reply::Failed(409)) {
            self.refresh()
        } else {
            Vec::new()
        }
    }

    /// The header's "Chat" (`<Link href="/">`).
    pub fn chat_link(&mut self) -> Vec<Out> {
        vec![Out::Navigate("/".into())]
    }
}
