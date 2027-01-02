//! [`SkillsPage`]: `app/[workspaceId]/skills/page.tsx` and its
//! `SkillEditor` as a model without GPUI. Each action returns the [`Out`]s
//! to carry out (the requests, a navigation); each reply comes back through
//! its `*_settled` method.
//!
//! The page's rules, as the TS runs them:
//! - mounting reads the list (`refresh`, page.tsx:104); so does Refresh,
//!   and so does flipping the scope toggle (`refresh` is memoized on
//!   `[cwd, iaScope]` and the effect re-runs on it, page.tsx:130). A read
//!   shows "loading…" and clears the error; when it lands with nothing
//!   selected, the first skill of the shown scope is selected
//!   (page.tsx:118-125);
//! - the list shows one scope (`account` the user's, `workspace` the
//!   project's, page.tsx:138), filtered by the trimmed, lower-cased search
//!   (page.tsx:244); the count is the shown scope's, unfiltered
//!   (page.tsx:141);
//! - the editor starts from the file's `raw` each time another skill is
//!   opened (its React `key`, page.tsx:338); typing makes it dirty; Save
//!   is enabled only when dirty and not saving; a save that answers ok
//!   re-reads the list, then clears dirty (page.tsx:449-455), unless more
//!   was typed meanwhile (GF373);
//! - another skill doesn't replace unsaved text without asking, nor does a
//!   skill just created (GF375; the TS drops the text);
//! - Delete asks `confirm()` first; ok drops the selection when it was
//!   the deleted skill and re-reads (page.tsx:162-175);
//! - "New skill" asks `prompt()` for a name; an empty answer or a cancel
//!   does nothing, a name failing `/^[\w.\-]+$/` gets the `alert()`; else
//!   the template goes out, and ok re-reads then selects it
//!   (page.tsx:180-203);
//! - a refused save / create / delete shows `<verb> failed: <error>` in the
//!   header; only a save clears the error before it sends (page.tsx:145);
//! - a new root under the page (the workspace's `rootPath` moved,
//!   U21p6i4) keeps the scope toggle, the search and the listings until
//!   the new read lands, and runs the TS's `[cwd]` effects again: the
//!   selection and the error cleared (page.tsx:91-99, so the editor
//!   unmounts) and the read (`refresh` is memoized on `[cwd, iaScope]`,
//!   page.tsx:101-137), which selects the new root's first skill. A read
//!   sent over a root the page left is dropped (the TS's reads have no
//!   abort, so its late reply would show the old root's skills).
//!
//! With no workspace (`cwd` empty) the reads still run but save, delete and
//! create do nothing (page.tsx:144, :163, :182).

use crate::data::Reply;
use crate::types::{
    self, CREATE_NAME_RULE, IaScope, ScopeFiles, SkillFile, SkillScope, is_creatable_name,
};

/// The opened skill (`active`, page.tsx:85).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Active {
    pub scope: SkillScope,
    pub name: String,
}

/// `SkillEditor`'s state (page.tsx:408-410), keyed by its skill.
#[derive(Clone, Debug, PartialEq)]
pub struct Editor {
    pub scope: SkillScope,
    pub name: String,
    pub draft: String,
    pub dirty: bool,
    pub saving: bool,
    /// The text of the save under way.
    sent: Option<String>,
    /// The file's text the draft is over.
    over: String,
    /// Which mount this is (a remount's late reply leaves the new one
    /// alone).
    pub generation: u64,
}

/// The page's `prompt()` / `alert()` / `confirm()`, drawn over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    /// "New skill name …": the create prompt for that scope, over the root
    /// it was asked over (`prompt()` blocks the page, U21p6i4).
    Create { scope: SkillScope, cwd: String },
    /// An `alert()`.
    Alert { message: String },
    /// The delete `confirm()`.
    Delete {
        message: String,
        scope: SkillScope,
        name: String,
        /// The root it was asked over: the browser's `confirm()` blocks the
        /// page, so its DELETE goes there even when the root moves under
        /// the dialog (U21p6i4).
        cwd: String,
    },
    /// Another skill is about to replace unsaved text (GF375; page.tsx drops
    /// it).
    Discard {
        message: String,
        scope: SkillScope,
        name: String,
    },
}

/// What runs once a re-read settles (the code after `await refresh()`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    Nothing,
    /// `onSave` answers true: the editor's `setSaving(false)` and
    /// `setDirty(false)`.
    Saved {
        editor: u64,
    },
    /// `onCreate`: `setActive({ scope, name })`.
    Created {
        scope: SkillScope,
        name: String,
    },
}

/// Which handler a `PUT` came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Put {
    Save { editor: u64 },
    Create { scope: SkillScope, name: String },
}

/// What the page asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/skills?cwd=`, answered through [`SkillsPage::list_settled`]
    /// with the same `cwd` and the toggle's side when it was sent (the
    /// `refresh` closure's).
    List {
        cwd: String,
        ia_scope: IaScope,
        after: After,
    },
    /// `PUT /api/skills {scope, cwd, name, raw}`, answered through
    /// [`SkillsPage::put_settled`].
    Put {
        put: Put,
        scope: SkillScope,
        cwd: String,
        name: String,
        raw: String,
    },
    /// `DELETE /api/skills/<name>?scope=&cwd=`, answered through
    /// [`SkillsPage::delete_settled`].
    Delete {
        scope: SkillScope,
        cwd: String,
        name: String,
    },
    /// `<Link href="/">` (the header's "Chat").
    Navigate(String),
}

/// The page's state (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct SkillsPage {
    cwd: String,
    pub ia_scope: IaScope,
    pub scopes: Vec<ScopeFiles>,
    pub active: Option<Active>,
    /// `useState(true)`.
    pub loading: bool,
    pub error: Option<String>,
    pub query: String,
    pub editor: Option<Editor>,
    editor_generation: u64,
    /// The draft Save last warned about.
    warned: Option<String>,
    pub dialog: Option<Dialog>,
}

impl SkillsPage {
    /// The page mounted over `cwd` (the active workspace's root, `""` for
    /// none), and its first read.
    pub fn mount(cwd: &str) -> (SkillsPage, Vec<Out>) {
        let mut page = SkillsPage {
            cwd: cwd.to_owned(),
            ia_scope: IaScope::Workspace,
            scopes: Vec::new(),
            active: None,
            loading: true,
            error: None,
            query: String::new(),
            editor: None,
            editor_generation: 0,
            warned: None,
            dialog: None,
        };
        let outs = page.refresh();
        (page, outs)
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// `useActiveCwd()` changed under the mounted page: the workspace's
    /// root moved (another client's save, another window's move), and the
    /// page stays, as the TS's does once `useWorkspaces`' re-read lands
    /// (U21p6i4). Its `[cwd]` effects run again: the selection and the
    /// error cleared (page.tsx:91-99; the editor, keyed by the selection,
    /// unmounts) and the read ("loading…", page.tsx:101), whose answer
    /// selects the new root's first skill. The scope toggle, the search,
    /// the listings (until the read lands), an open dialog and the writes
    /// in flight stay. The same root does nothing.
    pub fn set_cwd(&mut self, cwd: &str) -> Vec<Out> {
        if self.cwd == cwd {
            return Vec::new();
        }
        self.cwd = cwd.to_owned();
        self.active = None;
        self.error = None;
        self.reconcile_editor();
        self.refresh()
    }

    /// `refresh()` (page.tsx:104): "loading…", the error cleared, the read.
    pub fn refresh(&mut self) -> Vec<Out> {
        self.read(After::Nothing)
    }

    fn read(&mut self, after: After) -> Vec<Out> {
        self.loading = true;
        self.error = None;
        vec![Out::List {
            cwd: self.cwd.clone(),
            ia_scope: self.ia_scope,
            after,
        }]
    }

    /// A read over `cwd` landed (page.tsx:111-128). Its `after` runs once it
    /// settled, whatever it answered (`refresh` catches its own errors). A
    /// read over a root the page has since left is dropped (U21p6i4).
    pub fn list_settled(
        &mut self,
        cwd: &str,
        ia_scope: IaScope,
        reply: Result<Vec<ScopeFiles>, String>,
        after: After,
    ) -> Vec<Out> {
        if cwd != self.cwd {
            return Vec::new();
        }
        match reply {
            Ok(scopes) => {
                if self.active.is_none() {
                    let want = ia_scope.skill_scope();
                    self.active = scopes
                        .iter()
                        .filter(|s| s.scope == want)
                        .find_map(|s| s.files.first())
                        .map(|f| Active {
                            scope: f.scope,
                            name: f.name.clone(),
                        });
                }
                self.scopes = scopes;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
        match after {
            After::Nothing => {}
            After::Saved { editor } => {
                if let Some(e) = self.editor.as_mut().filter(|e| e.generation == editor) {
                    e.saving = false;
                    // What was typed meanwhile isn't saved.
                    let sent = e.sent.take();
                    e.dirty = sent.as_ref().is_none_or(|sent| *sent != e.draft);
                    e.over = sent.unwrap_or_default();
                }
            }
            // Unsaved text stays open; the new skill is in the list.
            After::Created { .. } if self.unsaved().is_some() => {}
            After::Created { scope, name } => self.active = Some(Active { scope, name }),
        }
        self.reconcile_editor();
        let raw = self.active_file().map(|f| f.raw.clone());
        if let Some(e) = self.editor.as_mut().filter(|e| e.dirty && !e.saving)
            && let Some(raw) = raw.filter(|raw| *raw != e.over)
        {
            self.error = Some(claudius_dialog::changed_notice(&e.name));
            e.over = raw;
        }
        Vec::new()
    }

    /// The scope toggle: another side re-reads (page.tsx:130).
    pub fn set_ia_scope(&mut self, side: IaScope) -> Vec<Out> {
        if self.ia_scope == side {
            return Vec::new();
        }
        self.ia_scope = side;
        self.refresh()
    }

    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_owned();
    }

    /// `query.trim().toLowerCase()` (page.tsx:215).
    pub fn q(&self) -> String {
        claudius_agent::js::trim(&self.query).to_lowercase()
    }

    /// The shown scope's listings (page.tsx:137).
    pub fn visible_scopes(&self) -> Vec<&ScopeFiles> {
        let want = self.ia_scope.skill_scope();
        self.scopes.iter().filter(|s| s.scope == want).collect()
    }

    /// The header's count: the shown scope's files, unfiltered.
    pub fn total_files(&self) -> usize {
        self.visible_scopes().iter().map(|s| s.files.len()).sum()
    }

    /// A listing's rows under the search (page.tsx:244).
    pub fn shown<'a>(&self, scope: &'a ScopeFiles) -> Vec<&'a SkillFile> {
        let q = self.q();
        if q.is_empty() {
            scope.files.iter().collect()
        } else {
            scope.files.iter().filter(|f| f.matches(&q)).collect()
        }
    }

    /// An emptied listing's line (page.tsx:264).
    pub fn empty_line(&self) -> &'static str {
        if self.q().is_empty() {
            "No skills here."
        } else {
            "No skills match."
        }
    }

    /// `activeFile` (page.tsx:207): the opened skill in any scope.
    pub fn active_file(&self) -> Option<&SkillFile> {
        let a = self.active.as_ref()?;
        self.scopes
            .iter()
            .find(|s| s.scope == a.scope)?
            .files
            .iter()
            .find(|f| f.name == a.name)
    }

    pub fn is_active(&self, f: &SkillFile) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.scope == f.scope && a.name == f.name)
    }

    /// The editor is mounted while the opened skill is listed, and
    /// remounted (its draft back to the file's `raw`) when another opens.
    fn reconcile_editor(&mut self) {
        let Some(file) = self.active_file() else {
            // Unsaved text outlives a list its file is missing from.
            if self.active.is_none() || self.unsaved().is_none() {
                self.editor = None;
            }
            return;
        };
        if self
            .editor
            .as_ref()
            .is_some_and(|e| e.scope == file.scope && e.name == file.name)
        {
            return;
        }
        let (scope, name, draft) = (file.scope, file.name.clone(), file.raw.clone());
        let over = draft.clone();
        self.editor_generation += 1;
        self.editor = Some(Editor {
            scope,
            name,
            draft,
            dirty: false,
            saving: false,
            sent: None,
            over,
            generation: self.editor_generation,
        });
    }

    /// A row's click (page.tsx:276). Over another skill's unsaved text it
    /// asks first.
    pub fn select(&mut self, scope: SkillScope, name: &str) {
        let other = (self.editor.as_ref()).filter(|e| e.scope != scope || e.name != name);
        if let Some(e) = other.filter(|e| e.dirty) {
            self.dialog = Some(Dialog::Discard {
                message: claudius_dialog::discard_question(&[&e.name]),
                scope,
                name: name.to_owned(),
            });
            return;
        }
        self.open(scope, name);
    }

    fn open(&mut self, scope: SkillScope, name: &str) {
        self.active = Some(Active {
            scope,
            name: name.to_owned(),
        });
        self.reconcile_editor();
    }

    /// The textarea's `onChange` (page.tsx:463).
    pub fn edit(&mut self, draft: &str) {
        if let Some(e) = self.editor.as_mut() {
            e.draft = draft.to_owned();
            e.dirty = true;
        }
    }

    /// Save's `disabled={!dirty || saving}` (page.tsx:456).
    pub fn can_save(&self) -> bool {
        self.editor.as_ref().is_some_and(|e| e.dirty && !e.saving)
    }

    /// Save (page.tsx:449, `onSave` page.tsx:143).
    pub fn save(&mut self) -> Vec<Out> {
        if !self.can_save() {
            return Vec::new();
        }
        let cwd = self.cwd.clone();
        let Some(e) = self.editor.as_mut() else {
            return Vec::new();
        };
        if cwd.is_empty() {
            // `if (!cwd) return false`: Saving… flashes, dirty stays.
            return Vec::new();
        }
        if let Some(why) = claudius_core::skills::lost_user_only(&e.draft)
            && self.warned.as_ref() != Some(&e.draft)
        {
            self.warned = Some(e.draft.clone());
            self.error = Some(format!("Not saved yet. {why}. Save again to keep it so."));
            return Vec::new();
        }
        e.saving = true;
        e.sent = Some(e.draft.clone());
        let out = Out::Put {
            put: Put::Save {
                editor: e.generation,
            },
            scope: e.scope,
            cwd,
            name: e.name.clone(),
            raw: e.draft.clone(),
        };
        self.error = None;
        vec![out]
    }

    /// A `PUT` answered.
    pub fn put_settled(&mut self, put: Put, reply: Reply) -> Vec<Out> {
        match (put, reply) {
            (Put::Save { editor }, Reply::Ok) => self.read(After::Saved { editor }),
            (Put::Create { scope, name }, Reply::Ok) => self.read(After::Created { scope, name }),
            // A lost connection too: the TS stays on "Saving…" (GF764).
            (Put::Save { editor }, Reply::Failed(e) | Reply::Rejected(e)) => {
                self.error = Some(format!("save failed: {e}"));
                if let Some(ed) = self.editor.as_mut().filter(|ed| ed.generation == editor) {
                    ed.saving = false;
                }
                Vec::new()
            }
            (Put::Create { .. }, Reply::Failed(e) | Reply::Rejected(e)) => {
                self.error = Some(format!("create failed: {e}"));
                Vec::new()
            }
        }
    }

    /// Delete (page.tsx:162): the `confirm()`.
    pub fn ask_delete(&mut self) {
        if self.cwd.is_empty() {
            return;
        }
        let Some(e) = &self.editor else {
            return;
        };
        self.dialog = Some(Dialog::Delete {
            message: types::delete_message(e.scope, &e.name),
            scope: e.scope,
            name: e.name.clone(),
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

    /// The skill with unsaved text, by name.
    pub fn unsaved(&self) -> Option<&str> {
        Some(&self.editor.as_ref().filter(|e| e.dirty)?.name)
    }

    /// The page again, as it was left with unsaved text: what it waited for
    /// is gone, and the list is read again.
    pub fn resume(&mut self, cwd: &str) -> Vec<Out> {
        self.cwd = cwd.to_owned();
        self.query.clear();
        self.dialog = None;
        if let Some(e) = self.editor.as_mut() {
            e.saving = false;
            e.sent = None;
        }
        self.refresh()
    }

    /// A `DELETE` answered (page.tsx:169-174).
    pub fn delete_settled(&mut self, scope: SkillScope, name: &str, reply: Reply) -> Vec<Out> {
        match reply {
            Reply::Ok => {
                if self
                    .active
                    .as_ref()
                    .is_some_and(|a| a.scope == scope && a.name == name)
                {
                    self.active = None;
                    self.reconcile_editor();
                }
                self.refresh()
            }
            Reply::Failed(e) | Reply::Rejected(e) => {
                self.error = Some(format!("delete failed: {e}"));
                Vec::new()
            }
        }
    }

    /// A scope's "New skill" (page.tsx:180): the `prompt()`.
    pub fn start_create(&mut self, scope: SkillScope) {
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
