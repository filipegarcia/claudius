//! [`PermissionsPage`]: `app/[workspaceId]/permissions/page.tsx` with its
//! hooks (`usePermissions`, `useAutoMode`, `useRecentDenials`) as a model
//! without GPUI. Each action returns the [`Out`]s to carry out; each reply
//! comes back through its `*_settled` method.
//!
//! The page's rules, as the TS runs them:
//! - mounting reads the rules of the workspace's root (`useActiveCwd()`,
//!   U13g2: `?cwd=`; "loading…", the toggles disabled until it lands) and
//!   the live sessions, to find the workspace's one and read its recent
//!   denials (page.tsx:53-93). A later read replaces an earlier one still
//!   in flight (the effect's abort). Every Project / Local save names the
//!   root too (`{scope, cwd, …}`), so the Workspace side's Project and
//!   Local files are that workspace's, not the server's own directory's.
//!   The page mounts with its root known (the host mounts it once the
//!   workspace list holds the route's workspace), so `usePermissions(null)`
//!   dropping saves while the workspace loads (CC 2.1.354) has nothing to
//!   drop here;
//! - a new root under the page (the workspace's `rootPath` moved, U21p6i2)
//!   reads the rules again for it (`usePermissions`' `[cwd]`,
//!   usePermissions.ts:66-125; "loading…" isn't shown again, the rules
//!   stay until the read lands) and looks the session up again (the
//!   page's `[cwd]` effect). Auto mode takes no cwd (the user file only).
//!   The denials are read again only for another session
//!   (`useRecentDenials`' `[sessionId]`), and a root with none keeps the
//!   last session's denials (its effect returns early and leaves them).
//!   Each change of the session drops the denials read in flight (the
//!   effect's abort, U21p6i5), so a late reply for the same session, read
//!   before a back-and-forth move, doesn't land;
//! - the header's toggle picks the files: Account shows the user file and
//!   the Rules / Auto mode tabs, Workspace the project and local files
//!   (`setIaScopeWithSnap`, page.tsx:83-94); "Project" is selected first;
//! - a rule is added trimmed, unless empty or already listed, and removed
//!   by value; either shows at once and sends only that change
//!   (`ruleDelta`, CC 2.1.323); a 200 shows the server's merged list
//!   (usePermissions.ts:186-198). A save's answer that lands after the
//!   root moved belongs to the old root and isn't shown (CC 2.1.354);
//! - the toggles patch one flag; "Deny instead of prompting" is the user
//!   file's;
//! - a refused save shows the server's `{error}` (or `save failed:
//!   <status>`) in a banner and reads the rules again, which rolls the
//!   change back; the banner stays through that read, until a save lands
//!   (`settle`, CC 2.1.326);
//! - the Auto mode tab reads `autoMode` each time it opens; each list is a
//!   draft committed on blur or on its "Keep built-in rules" box, and
//!   "Reset to defaults" asks first (page.tsx:369-527, useAutoMode.ts).

use serde_json::{Map, Value};

use crate::data::{Delta, Reply, Save, SaveReply};
use crate::lint::{PermissionRuleCheck, validate_permission_rule};
use crate::types::{self, Flag, IaScope, RecentDenial, RuleKind, Scope, ScopedRules, Section, Tab};

/// `autoMode` is only ever read from and written to the user settings file
/// (useAutoMode.ts:11, CC 2.1.327).
const AUTO_MODE_FILE: &str = "~/.claude/settings.json";

/// CC 2.1.332: why Add refused a rule column's draft (page.tsx:565).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleRefusal {
    pub error: String,
    pub suggestion: Option<String>,
}

/// What the page asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/settings/permissions?cwd=` for the workspace root `cwd`,
    /// answered through [`PermissionsPage::rules_settled`] with its ticket.
    Rules { cwd: String, ticket: u64 },
    /// `POST /api/settings/permissions`, answered through
    /// [`PermissionsPage::save_settled`].
    Save(Save),
    /// `GET /api/sessions` for the root `cwd`, answered through
    /// [`PermissionsPage::session_settled`] with its ticket.
    Sessions { cwd: String, ticket: u64 },
    /// `GET /api/sessions/<id>/denials`, answered through
    /// [`PermissionsPage::denials_settled`] with its ticket.
    Denials { session_id: String, ticket: u64 },
    /// `GET /api/settings/auto-mode` for the tab's mount `generation`,
    /// answered through [`PermissionsPage::auto_settled`].
    AutoMode { generation: u64, ticket: u64 },
    /// `POST /api/settings/auto-mode {patch: {key: value}}`, answered
    /// through [`PermissionsPage::auto_save_settled`]. A list goes with the
    /// one it was made from in `base` (GF220).
    AutoSave {
        generation: u64,
        key: String,
        value: Value,
        base: Option<Value>,
    },
    /// `DELETE /api/settings/auto-mode`, answered through
    /// [`PermissionsPage::auto_reset_settled`].
    AutoReset { generation: u64 },
    /// `<Link href="/">` (the header's "Chat").
    Navigate(String),
}

/// A save before the rules were read.
pub const NOT_READ: &str =
    "Not saved: the rules in ~/.claude/settings.json haven't been read. Open this tab again.";

/// One `AutoModeSection`'s textarea (page.tsx:476-480).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SectionDraft {
    pub draft: String,
    /// `lastSyncedRef`: the list last loaded or committed.
    pub last_synced: String,
    /// The box was unticked with no rule in the list.
    pub dropped: bool,
}

/// `AutoModeTab` and its `useAutoMode`, while the tab is open.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoMode {
    pub config: Map<String, Value>,
    /// Whether `config` has been read: nothing is saved over what wasn't
    /// (GF220).
    pub read: bool,
    pub loading: bool,
    pub error: Option<String>,
    /// CC 2.1.327: the last failed save or reset, kept through the rollback
    /// read until a write lands.
    pub save_error: Option<String>,
    ticket: u64,
    /// Which mount this is (a closed tab's late reply is dropped).
    pub generation: u64,
    pub sections: [SectionDraft; 4],
    /// The reset `confirm()` is open.
    pub confirm_reset: bool,
}

impl AutoMode {
    pub fn section(&self, s: Section) -> &SectionDraft {
        &self.sections[s.index()]
    }

    /// `hasConfig` (page.tsx:371).
    pub fn has_config(&self) -> bool {
        types::has_config(&self.config)
    }

    /// `keepDefaults` of a section (page.tsx:474).
    pub fn keep_defaults(&self, s: Section) -> bool {
        types::keep_defaults(self.config.get(s.key())) && !self.section(s).dropped
    }

    /// The `[value]` effect (page.tsx:482-488) after the config changed:
    /// a section whose list no longer joins to what was last synced shows
    /// the new list.
    fn resync(&mut self) {
        for s in Section::ALL {
            let joined = types::custom_text(self.config.get(s.key()));
            let d = &mut self.sections[s.index()];
            if joined != d.last_synced {
                d.last_synced = joined.clone();
                d.draft = joined;
            }
        }
    }
}

/// The page's state (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct PermissionsPage {
    cwd: String,
    pub rules: ScopedRules,
    /// `useState(true)`.
    pub loading: bool,
    pub error: Option<String>,
    /// CC 2.1.326: the last failed save's message, until one lands.
    pub save_error: Option<String>,
    /// CC 2.1.327: the Auto mode tab's last failed save or reset, lifted so
    /// it shows in the same out-of-scroll strip (page.tsx:67).
    pub auto_mode_save_error: Option<String>,
    read_ticket: u64,
    pub scope: Scope,
    pub ia_scope: IaScope,
    pub tab: Tab,
    /// Each `RuleColumn`'s `draft`, by [`RuleKind::ALL`]'s order.
    pub drafts: [String; 3],
    /// CC 2.1.332: each `RuleColumn`'s `refusal`, by [`RuleKind::ALL`]'s order.
    pub refusals: [Option<RuleRefusal>; 3],
    pub session_id: Option<String>,
    /// The latest session lookup's ticket: a lookup for a root the page
    /// has left is dropped (the `[cwd]` effect's `cancelled`).
    lookup_ticket: u64,
    /// The latest denials read's ticket, bumped by each change of the
    /// session: a read for an earlier session value is dropped (the
    /// `[sessionId]` effect's abort, U21p6i5).
    denials_ticket: u64,
    pub denials: Vec<RecentDenial>,
    pub auto: Option<AutoMode>,
    auto_generation: u64,
}

fn kind_index(kind: RuleKind) -> usize {
    match kind {
        RuleKind::Allow => 0,
        RuleKind::Ask => 1,
        RuleKind::Deny => 2,
    }
}

impl PermissionsPage {
    /// The page mounted over the workspace root `cwd` (`""` for none): the
    /// rules read and the sessions read.
    pub fn mount(cwd: &str) -> (PermissionsPage, Vec<Out>) {
        let page = PermissionsPage {
            cwd: cwd.to_owned(),
            rules: ScopedRules::default(),
            loading: true,
            error: None,
            save_error: None,
            auto_mode_save_error: None,
            read_ticket: 1,
            scope: Scope::Project,
            ia_scope: IaScope::Workspace,
            tab: Tab::Rules,
            drafts: Default::default(),
            refusals: Default::default(),
            session_id: None,
            lookup_ticket: 1,
            denials_ticket: 0,
            denials: Vec::new(),
            auto: None,
            auto_generation: 0,
        };
        let outs = vec![
            Out::Rules {
                cwd: page.cwd.clone(),
                ticket: 1,
            },
            Out::Sessions {
                cwd: page.cwd.clone(),
                ticket: 1,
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
    /// (U21p6i2). The `[cwd]` effects run again: the rules read for the new
    /// root (`usePermissions(cwd)`, U13g2; `loading` as it was, the rules
    /// shown until it lands) and the session lookup (page.tsx:78-91), each
    /// dropping its earlier one still in flight. The scope, the tab, the
    /// drafts and the denials shown stay; the saves in flight go on, and
    /// land as [`PermissionsPage::save_settled`] says. The same root does
    /// nothing.
    pub fn set_cwd(&mut self, cwd: &str) -> Vec<Out> {
        if self.cwd == cwd {
            return Vec::new();
        }
        self.cwd = cwd.to_owned();
        self.read_ticket += 1;
        self.lookup_ticket += 1;
        vec![
            Out::Rules {
                cwd: self.cwd.clone(),
                ticket: self.read_ticket,
            },
            Out::Sessions {
                cwd: self.cwd.clone(),
                ticket: self.lookup_ticket,
            },
        ]
    }

    /// `refresh()` (usePermissions.ts:100): "loading…" and a new read; an
    /// earlier read in flight is dropped.
    pub fn refresh(&mut self) -> Vec<Out> {
        self.loading = true;
        self.read_ticket += 1;
        vec![Out::Rules {
            cwd: self.cwd.clone(),
            ticket: self.read_ticket,
        }]
    }

    /// The rules read landed (usePermissions.ts:59-95).
    pub fn rules_settled(&mut self, ticket: u64, reply: Result<ScopedRules, String>) -> Vec<Out> {
        if ticket != self.read_ticket {
            return Vec::new();
        }
        match reply {
            Ok(rules) => {
                self.rules = rules;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
        Vec::new()
    }

    /// The sessions read landed: the workspace's live session, whose
    /// denials are read next (`if (!sessionId) return`). A lookup for a
    /// root the page has left is dropped (`if (cancelled) return`). The
    /// same session again (a root moved with its sessions) reads nothing:
    /// `setSessionId` keeps the state, so `useRecentDenials`' effect
    /// doesn't run. Another session, or none, drops the denials read in
    /// flight (the effect's cleanup aborts it, useRecentDenials.ts:66).
    pub fn session_settled(&mut self, ticket: u64, session_id: Option<String>) -> Vec<Out> {
        if ticket != self.lookup_ticket || session_id == self.session_id {
            return Vec::new();
        }
        self.session_id = session_id.clone();
        self.denials_ticket += 1;
        match session_id.filter(|s| !s.is_empty()) {
            Some(session_id) => vec![Out::Denials {
                session_id,
                ticket: self.denials_ticket,
            }],
            None => Vec::new(),
        }
    }

    /// The denials read landed (useRecentDenials.ts:43-56); an error isn't
    /// shown and leaves the list. A read the session has changed since
    /// (even to the same id again, after another) is dropped (U21p6i5).
    pub fn denials_settled(
        &mut self,
        ticket: u64,
        reply: Result<Vec<RecentDenial>, String>,
    ) -> Vec<Out> {
        if ticket != self.denials_ticket {
            return Vec::new();
        }
        if let Ok(d) = reply {
            self.denials = d;
        }
        Vec::new()
    }

    /// `[...denials].reverse()`: the newest first (page.tsx:334).
    pub fn denials_newest_first(&self) -> Vec<&RecentDenial> {
        self.denials.iter().rev().collect()
    }

    /// `setIaScopeWithSnap` (page.tsx:83).
    pub fn set_ia_scope(&mut self, next: IaScope) -> Vec<Out> {
        self.ia_scope = next;
        if next == IaScope::Account {
            self.scope = Scope::User;
        } else {
            if self.scope == Scope::User {
                self.scope = Scope::Project;
            }
            self.set_tab(Tab::Rules);
        }
        Vec::new()
    }

    /// The scope buttons shown (page.tsx:92).
    pub fn visible_scopes(&self) -> &'static [Scope] {
        self.ia_scope.scopes()
    }

    /// A scope button (page.tsx:148).
    pub fn set_scope(&mut self, scope: Scope) -> Vec<Out> {
        self.scope = scope;
        Vec::new()
    }

    /// The tabs show on the account side only (page.tsx:168).
    pub fn shows_tabs(&self) -> bool {
        self.ia_scope == IaScope::Account
    }

    /// The Auto mode tab is the one shown (page.tsx:193).
    pub fn shows_auto_mode(&self) -> bool {
        self.tab == Tab::AutoMode && self.ia_scope == IaScope::Account
    }

    /// A tab button (page.tsx:179). Opening Auto mode mounts it (a read),
    /// and unmounts the rule columns (their drafts go); leaving it unmounts
    /// it.
    pub fn set_tab(&mut self, tab: Tab) -> Vec<Out> {
        if self.tab == tab {
            return Vec::new();
        }
        self.tab = tab;
        match tab {
            Tab::Rules => {
                self.auto = None;
                Vec::new()
            }
            Tab::AutoMode => {
                self.drafts = Default::default();
                self.refusals = Default::default();
                // AutoModeTab mounts with `saveError = null` and syncs it to
                // the page (page.tsx:389-391).
                self.auto_mode_save_error = None;
                self.auto_generation += 1;
                let generation = self.auto_generation;
                self.auto = Some(AutoMode {
                    config: Map::new(),
                    read: false,
                    loading: true,
                    error: None,
                    save_error: None,
                    ticket: 1,
                    generation,
                    sections: Default::default(),
                    confirm_reset: false,
                });
                vec![Out::AutoMode {
                    generation,
                    ticket: 1,
                }]
            }
        }
    }

    // ---- the rules ---------------------------------------------------------------

    /// The shown file's list of `kind`.
    pub fn list(&self, kind: RuleKind) -> &Vec<String> {
        self.rules.get(self.scope).list(kind)
    }

    pub fn draft(&self, kind: RuleKind) -> &str {
        &self.drafts[kind_index(kind)]
    }

    /// CC 2.1.332: the column's current refusal, if Add rejected the draft.
    pub fn refusal(&self, kind: RuleKind) -> Option<&RuleRefusal> {
        self.refusals[kind_index(kind)].as_ref()
    }

    /// The column's input (`setDraft`, `setRefusal(null)`, page.tsx:694-697).
    pub fn set_draft(&mut self, kind: RuleKind, text: &str) -> Vec<Out> {
        let i = kind_index(kind);
        self.drafts[i] = text.to_owned();
        self.refusals[i] = None;
        Vec::new()
    }

    /// The + button's `disabled={!draft.trim()}` (page.tsx:704).
    pub fn can_submit(&self, kind: RuleKind) -> bool {
        !claudius_agent::js::trim(self.draft(kind)).is_empty()
    }

    /// The form's submit (page.tsx:680-689): CC 2.1.332 validates the trimmed
    /// draft first; if the engine would skip it, the draft stays and the
    /// column shows the reason. Otherwise `onAdd(draft)` and clear the draft.
    pub fn submit(&mut self, kind: RuleKind) -> Vec<Out> {
        if !self.can_submit(kind) {
            return Vec::new();
        }
        let trimmed = claudius_agent::js::trim(self.draft(kind));
        if let PermissionRuleCheck::Invalid {
            error, suggestion, ..
        } = validate_permission_rule(trimmed, kind)
        {
            self.refusals[kind_index(kind)] = Some(RuleRefusal { error, suggestion });
            return Vec::new();
        }
        let i = kind_index(kind);
        let draft = std::mem::take(&mut self.drafts[i]);
        self.refusals[i] = None;
        self.add(kind, &draft)
    }

    /// `add` (page.tsx:103-112): trimmed, not empty, valid for `kind`, not
    /// already listed.
    pub fn add(&mut self, kind: RuleKind, value: &str) -> Vec<Out> {
        let v = claudius_agent::js::trim(value);
        if v.is_empty() || !validate_permission_rule(v, kind).is_valid() {
            return Vec::new();
        }
        let scope = self.scope;
        let cur = self.rules.get_mut(scope).list_mut(kind);
        if cur.iter().any(|r| r == v) {
            return Vec::new();
        }
        cur.push(v.to_owned());
        vec![Out::Save(Save::Rule {
            scope,
            cwd: self.cwd.clone(),
            kind,
            delta: Delta::Add(v.to_owned()),
        })]
    }

    /// `remove` (page.tsx:104): every copy of `value` goes.
    pub fn remove(&mut self, kind: RuleKind, value: &str) -> Vec<Out> {
        let scope = self.scope;
        self.rules
            .get_mut(scope)
            .list_mut(kind)
            .retain(|r| r != value);
        vec![Out::Save(Save::Rule {
            scope,
            cwd: self.cwd.clone(),
            kind,
            delta: Delta::Remove(value.to_owned()),
        })]
    }

    /// Whether a flag's checkbox is on, as drawn: the shown file's, or the
    /// user file's for "Deny instead of prompting" (page.tsx:210, :239,
    /// :265).
    pub fn flag(&self, flag: Flag) -> bool {
        match flag {
            Flag::DenyInsteadOfPrompting => self.rules.user.flag(flag),
            _ => self.rules.get(self.scope).flag(flag),
        }
    }

    /// The flags shown: the deny one on the account side only
    /// (page.tsx:260).
    pub fn flags(&self) -> Vec<Flag> {
        let mut out = vec![Flag::BlockReads, Flag::BlockWrites];
        if self.ia_scope == IaScope::Account {
            out.push(Flag::DenyInsteadOfPrompting);
        }
        out
    }

    /// A flag's checkbox (`disabled={loading}`): shown at once, then the
    /// patch.
    pub fn set_flag(&mut self, flag: Flag, on: bool) -> Vec<Out> {
        if self.loading {
            return Vec::new();
        }
        let scope = match flag {
            Flag::DenyInsteadOfPrompting => Scope::User,
            _ => self.scope,
        };
        self.rules.get_mut(scope).set_flag(flag, on);
        vec![Out::Save(Save::Flag {
            scope,
            cwd: self.cwd.clone(),
            flag,
            on,
        })]
    }

    /// A save answered: `settle` (usePermissions.ts:147-160), then for a
    /// rule the server's merged list (usePermissions.ts:186-198).
    ///
    /// CC 2.1.354: a save made under another root than the page's now (the
    /// workspace's root moved, [`Self::set_cwd`]) belongs to that root.
    /// For a Project or Local save nothing of its answer shows (`settle`'s
    /// `forCwd`: no banner, no rollback read, the banner not cleared); a
    /// user-scope one still settles, but its merged list isn't shown
    /// (`if (cwdRef.current !== cwd) return`).
    pub fn save_settled(&mut self, save: &Save, reply: SaveReply) -> Vec<Out> {
        let moved = save.cwd() != self.cwd;
        if moved && save.scope() != Scope::User {
            return Vec::new();
        }
        match reply {
            SaveReply::Ok(body) => {
                self.save_error = None;
                if let Save::Rule { scope, kind, .. } = save
                    && !moved
                    && let Some(merged) = merged_list(body.as_ref(), *kind)
                {
                    *self.rules.get_mut(*scope).list_mut(*kind) = merged;
                }
                Vec::new()
            }
            SaveReply::Failed { status, body } => {
                let error = body
                    .as_ref()
                    .and_then(|b| b.get("error"))
                    .and_then(Value::as_str)
                    .filter(|e| !e.is_empty())
                    .map(str::to_owned);
                self.save_error = Some(error.unwrap_or_else(|| format!("save failed: {status}")));
                self.refresh()
            }
            SaveReply::Rejected(detail) => {
                self.save_error = Some(format!(
                    "Not saved: couldn't reach Claudius to update the {} permissions ({detail}).",
                    save.scope().as_str()
                ));
                if moved {
                    return self.refresh();
                }
                self.undo(save);
                self.refresh()
            }
        }
    }

    /// Takes back what a save that never arrived showed: a read that fails
    /// too would leave it. A rule's text goes back in its empty box.
    fn undo(&mut self, save: &Save) {
        match save {
            Save::Rule {
                scope, kind, delta, ..
            } => {
                let list = self.rules.get_mut(*scope).list_mut(*kind);
                match delta {
                    Delta::Add(v) => {
                        list.retain(|r| r != v);
                        let draft = &mut self.drafts[kind_index(*kind)];
                        if draft.is_empty() {
                            draft.clone_from(v);
                        }
                    }
                    Delta::Remove(v) if !list.contains(v) => list.push(v.clone()),
                    Delta::Remove(_) => {}
                }
            }
            Save::Flag {
                scope, flag, on, ..
            } => {
                let rules = self.rules.get_mut(*scope);
                if rules.flag(*flag) == *on {
                    rules.set_flag(*flag, !on);
                }
            }
        }
    }

    // ---- the auto-mode tab ---------------------------------------------------------

    fn auto_of(&mut self, generation: u64) -> Option<&mut AutoMode> {
        self.auto.as_mut().filter(|a| a.generation == generation)
    }

    /// `useAutoMode`'s `refresh` (useAutoMode.ts:46).
    fn auto_refresh(&mut self) -> Vec<Out> {
        let Some(a) = self.auto.as_mut() else {
            return Vec::new();
        };
        a.loading = true;
        a.ticket += 1;
        vec![Out::AutoMode {
            generation: a.generation,
            ticket: a.ticket,
        }]
    }

    /// The auto-mode read landed (useAutoMode.ts:31-41).
    pub fn auto_settled(
        &mut self,
        generation: u64,
        ticket: u64,
        reply: Result<Map<String, Value>, String>,
    ) -> Vec<Out> {
        let Some(a) = self.auto_of(generation).filter(|a| a.ticket == ticket) else {
            return Vec::new();
        };
        match reply {
            Ok(config) => {
                a.config = config;
                a.read = true;
                if a.save_error.as_deref() == Some(NOT_READ) {
                    a.save_error = None;
                }
                a.error = None;
                a.resync();
            }
            Err(e) => a.error = Some(e),
        }
        a.loading = false;
        Vec::new()
    }

    /// `updateConfig({ [key]: value })` (useAutoMode.ts:51): shown at once
    /// (`{...prev, ...patch}`), then posted.
    fn update_config(&mut self, key: &str, value: Value) -> Vec<Out> {
        let Some(a) = self.auto.as_mut() else {
            return Vec::new();
        };
        if !a.read {
            a.save_error = Some(NOT_READ.to_owned());
            return Vec::new();
        }
        let before = a.config.insert(key.to_owned(), value.clone());
        a.resync();
        let base = value.is_array().then(|| match before {
            Some(list @ Value::Array(_)) => list,
            _ => Value::Array(Vec::new()),
        });
        vec![Out::AutoSave {
            generation: a.generation,
            key: key.to_owned(),
            value,
            base,
        }]
    }

    /// The "Classify all shell commands" checkbox (page.tsx:415).
    pub fn set_classify_all_shell(&mut self, on: bool) -> Vec<Out> {
        self.update_config("classifyAllShell", Value::Bool(on))
    }

    /// A section's textarea (`setDraft`).
    pub fn edit_section(&mut self, s: Section, text: &str) -> Vec<Out> {
        if let Some(a) = self.auto.as_mut() {
            a.sections[s.index()].draft = text.to_owned();
        }
        Vec::new()
    }

    /// `commit(nextDraft, nextKeepDefaults)` (page.tsx:490).
    fn commit(&mut self, s: Section, keep: bool) -> Vec<Out> {
        let Some(a) = self.auto.as_mut() else {
            return Vec::new();
        };
        if !a.read {
            // The draft stays as typed for when the list is there.
            a.save_error = Some(NOT_READ.to_owned());
            return Vec::new();
        }
        let d = &mut a.sections[s.index()];
        let lines = types::commit_lines(&d.draft);
        d.last_synced = lines.join("\n");
        // With no rule listed the built-in ones apply all the same: that the
        // box was unticked counts from the first rule on.
        d.dropped = !keep && lines.is_empty();
        let list = types::saved_list(&lines, keep);
        self.update_config(
            s.key(),
            Value::Array(list.into_iter().map(Value::String).collect()),
        )
    }

    /// The textarea's `onBlur` (page.tsx:520): committed as it is, unless it
    /// has the list as it was read (GF220).
    pub fn blur_section(&mut self, s: Section) -> Vec<Out> {
        let Some(keep) = self.auto.as_ref().map(|a| a.keep_defaults(s)) else {
            return Vec::new();
        };
        let Some(a) = self.auto.as_ref() else {
            return Vec::new();
        };
        let saved = types::custom_text(a.config.get(s.key()));
        if types::commit_lines(&a.section(s).draft) == types::commit_lines(&saved) {
            return Vec::new();
        }
        self.commit(s, keep)
    }

    /// The "Keep built-in rules" checkbox (page.tsx:510).
    pub fn set_keep_defaults(&mut self, s: Section, keep: bool) -> Vec<Out> {
        self.commit(s, keep)
    }

    /// An auto-mode save answered (useAutoMode.ts:80-86, CC 2.1.327):
    /// clears `save_error` on ok; otherwise records the server's `{error}` or
    /// the request-failed message naming `~/.claude/settings.json` and rolls
    /// back with a re-read.
    pub fn auto_save_settled(&mut self, generation: u64, reply: Reply) -> Vec<Out> {
        let Some(a) = self.auto_of(generation) else {
            return Vec::new();
        };
        match auto_mode_failure_message(&reply) {
            None => {
                a.save_error = None;
                self.auto_mode_save_error = None;
                Vec::new()
            }
            Some(msg) => {
                a.save_error = Some(msg.clone());
                self.auto_mode_save_error = Some(msg);
                self.auto_refresh()
            }
        }
    }

    /// "Reset to defaults" (`disabled={!hasConfig}`): the `confirm()`.
    pub fn ask_reset(&mut self) -> Vec<Out> {
        if let Some(a) = self.auto.as_mut().filter(|a| a.has_config()) {
            a.confirm_reset = true;
        }
        Vec::new()
    }

    /// The `confirm()`'s answer: OK clears the lists at once, then the
    /// DELETE (useAutoMode.ts:70).
    pub fn answer_reset(&mut self, ok: bool) -> Vec<Out> {
        let Some(a) = self.auto.as_mut().filter(|a| a.confirm_reset) else {
            return Vec::new();
        };
        a.confirm_reset = false;
        if !ok {
            return Vec::new();
        }
        a.config = Map::new();
        a.resync();
        vec![Out::AutoReset {
            generation: a.generation,
        }]
    }

    /// The DELETE answered (useAutoMode.ts:95-99, CC 2.1.327): clears
    /// `save_error` on ok, otherwise records the failure message, and re-reads
    /// either way.
    pub fn auto_reset_settled(&mut self, generation: u64, reply: Reply) -> Vec<Out> {
        let Some(a) = self.auto_of(generation) else {
            return Vec::new();
        };
        match auto_mode_failure_message(&reply) {
            None => {
                a.save_error = None;
                self.auto_mode_save_error = None;
            }
            Some(msg) => {
                a.save_error = Some(msg.clone());
                self.auto_mode_save_error = Some(msg);
            }
        }
        self.auto_refresh()
    }

    /// The header's "Chat" (`<Link href="/">`).
    pub fn chat_link(&mut self) -> Vec<Out> {
        vec![Out::Navigate("/".into())]
    }
}

/// `settingsRequestFailedMessage` / `failed` in `useAutoMode.ts:60-99`
/// (CC 2.1.327).
fn auto_mode_failure_message(reply: &Reply) -> Option<String> {
    match reply {
        Reply::Ok => None,
        Reply::Failed { status, body } => {
            let server_err = body
                .as_ref()
                .and_then(|b| b.get("error"))
                .and_then(Value::as_str)
                .filter(|e| !e.is_empty())
                .map(str::to_owned);
            Some(server_err.unwrap_or_else(|| {
                format!("Not saved: couldn't update {AUTO_MODE_FILE} (HTTP {status}).")
            }))
        }
        Reply::Rejected(detail) => Some(format!(
            "Not saved: couldn't reach Claudius to update {AUTO_MODE_FILE} ({detail})."
        )),
    }
}

/// `body?.settings?.permissions?.[kind]` when it is an array of strings
/// (usePermissions.ts:190-197).
pub fn merged_list(body: Option<&Value>, kind: RuleKind) -> Option<Vec<String>> {
    let merged = body?
        .get("settings")?
        .get("permissions")?
        .get(kind.as_str())?
        .as_array()?;
    merged
        .iter()
        .map(|r| r.as_str().map(str::to_owned))
        .collect()
}
