//! [`MemoryPage`]: `app/[workspaceId]/memory/page.tsx` and its hooks as a
//! model without GPUI. Each action returns the [`Out`]s to carry out (the
//! requests, a navigation); each reply comes back through its `*_settled`
//! method.
//!
//! The page's rules, as the TS runs them:
//! - three sections side by side: CLAUDE.md, Auto-memory and Rules. The
//!   header's scope toggle remounts the CLAUDE.md section (`key={iaScope}`,
//!   page.tsx:69) and the Rules one (`key={`rules-${iaScope}`}`, :71): each
//!   reads again from scratch (tab, draft, open file, create form all
//!   reset). The Auto-memory section is not keyed: it keeps its state and
//!   only draws a note on the account side (page.tsx:284);
//! - **CLAUDE.md** (useClaudeMd.ts, page.tsx:78): both reads at once; the
//!   tab's draft is re-seeded from its file each time the tab or its
//!   content changes (dirty and the save error cleared, page.tsx:95-102), so
//!   switching tabs drops an unsaved edit; Save is enabled when dirty and
//!   not saving; ok re-reads (Loading…) and clears dirty, a refusal keeps
//!   the draft and shows the route's error (CC 2.1.326);
//! - **Auto-memory / Rules** (useAutoMemory.ts / useRules.ts, page.tsx:257,
//!   :751): the list, searched by name; opening a file reads it ("Loading…"
//!   until it lands, forever when the read fails); the edit form is seeded
//!   from that read; Save re-reads it and the list; Delete asks `confirm()`;
//!   the create form toggles from the header's `+` (auto-memory's is
//!   disabled while its list loads), ok closes it and opens the new file;
//!   a refused create or save, and an auto memory's refused delete, shows
//!   `<status>: <error>` in its form; a rule's refused delete shows
//!   nothing;
//! - a new root under the page (the workspace's `rootPath` moved,
//!   U21p6i4) keeps every section's state (the scope toggle, the search,
//!   the CLAUDE.md tab and draft, the open files and their forms, the
//!   create forms, the `confirm()`) and runs the `[cwd]` reads again, with
//!   no "loading…": both CLAUDE.md reads (`[cwd, refetchTrigger]`,
//!   useClaudeMd.ts:41-70; a new file's content re-seeds the tab's draft),
//!   each list (useAutoMemory.ts:17-39; useRules.ts' `queryString` is
//!   memoized on `[scope, cwd]`, :30-56, so the account side's user rules
//!   are read again too), and each open file (`readFile` is memoized on
//!   the cwd, so the `[active, readFile, reloadKey]` effect re-runs,
//!   page.tsx:277, :769). The open file's form stays (its key is the file
//!   and `reloadKey`): its fields keep what was typed and its `raw`
//!   follows; a file the new root lacks reads `null`, "Loading…". Replies
//!   for a root the page left are dropped (the reads' abort; `readFile`
//!   has none, so its late reply would show the old root's file).
//! - what is typed while a save runs stays, unsaved, and an answer about one
//!   file leaves another one alone (GF187, GF373); another tab, scope or file
//!   asks before it replaces unsaved text (GF375). The TS drops the text.
//!
//! With no workspace (`cwd` empty) the CLAUDE.md and auto-memory hooks
//! never read (`if (!cwd) return`: loading forever), the project rules
//! neither; a CLAUDE.md save answers `no cwd`.

use claudius_agent::js;
use claudius_core::js_string;

use crate::data::{FileRead, Kind, NewFile, Patch, Reply};
use crate::types::{
    self, ClaudeMdRead, IaScope, Listing, MEMORY_INDEX, MdFile, MemoryType, Parsed, Resolved,
    Scope, ScopeFile, is_valid_filename, parse_frontmatter,
};

/// The two file sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Auto,
    Rules,
}

/// The CLAUDE.md section's state (page.tsx:79-102).
#[derive(Clone, Debug, PartialEq)]
pub struct ClaudeMd {
    /// Which mount this is (a remount drops the old one's replies).
    pub mount: u64,
    pub scopes: Vec<ScopeFile>,
    pub resolved: Option<Resolved>,
    /// `useState(true)`.
    pub loading: bool,
    pub error: Option<String>,
    pub active: Scope,
    pub draft: String,
    pub dirty: bool,
    pub saving: bool,
    pub save_error: Option<String>,
    pub show_resolved: bool,
    seed_key: (Scope, String),
    read: u64,
    /// The tab and the text of the save under way.
    sent: Option<(Scope, String)>,
    /// A read landed: the draft is over its file's text.
    seeded: bool,
}

impl ClaudeMd {
    fn new(mount: u64, ia: IaScope) -> ClaudeMd {
        let active = ia.first_claude_md_scope();
        ClaudeMd {
            mount,
            scopes: Vec::new(),
            resolved: None,
            loading: true,
            error: None,
            active,
            draft: String::new(),
            dirty: false,
            saving: false,
            save_error: None,
            show_resolved: false,
            seed_key: (active, String::new()),
            read: 0,
            sent: None,
            seeded: false,
        }
    }

    /// `scopes.find((s) => s.scope === active)` (page.tsx:103).
    pub fn active_file(&self) -> Option<&ScopeFile> {
        self.file(self.active)
    }

    pub fn file(&self, scope: Scope) -> Option<&ScopeFile> {
        self.scopes.iter().find(|s| s.scope == scope)
    }

    /// The "store previous props" re-seed (page.tsx:94-102).
    fn reseed(&mut self) {
        let content = self
            .active_file()
            .map(|f| f.content.clone())
            .unwrap_or_default();
        let key = (self.active, content);
        if self.seed_key != key {
            self.draft = key.1.clone();
            self.seed_key = key;
            self.dirty = false;
            self.save_error = None;
        }
    }

    /// [`Self::reseed`] after a read: unsaved text of this tab stays, over
    /// the file's new text.
    fn rebase(&mut self) {
        if !self.dirty || !self.seeded || self.seed_key.0 != self.active {
            return self.reseed();
        }
        let Some(file) = self.active_file() else {
            return;
        };
        let (content, path) = (file.content.clone(), file.shown_path().map(str::to_owned));
        self.dirty = self.draft != content;
        if self.dirty && self.seed_key.1 != content {
            let name = path.as_deref().unwrap_or("CLAUDE.md");
            self.save_error = Some(claudius_dialog::changed_notice(name));
        }
        self.seed_key.1 = content;
    }

    /// The tab's tooltip / description (CC 2.1.334): names the resolved user
    /// file (`displayPath ?? path`) when loaded, falling back to the literal.
    pub fn scope_hint(&self, scope: Scope) -> String {
        if scope == Scope::User {
            return self
                .file(Scope::User)
                .and_then(ScopeFile::shown_path)
                .unwrap_or_else(|| types::scope_hint(Scope::User))
                .to_owned();
        }
        types::scope_hint(scope).to_owned()
    }

    /// The path bar's displayed path (`displayPath ?? path ?? "—"`) (CC 2.1.334).
    pub fn active_path_display(&self) -> String {
        self.active_file()
            .and_then(ScopeFile::shown_path)
            .unwrap_or(types::DASH)
            .to_owned()
    }

    /// Whether the active file is locked read-only (unsupported encoding or
    /// `~` `CLAUDE_CONFIG_DIR`, CC 2.1.335 / CC 2.1.352).
    pub fn encoding_locked(&self) -> bool {
        self.active_file().is_some_and(ScopeFile::is_locked)
    }

    /// The read-only notice over the editor (page.tsx:184-191): the file's
    /// or, when it doesn't exist yet, its folder's.
    pub fn read_only_notice(&self) -> Option<&'static str> {
        let f = self.active_file()?;
        if !f.read_only || self.show_resolved {
            return None;
        }
        Some(if f.exists {
            types::MEMORY_READONLY_NOTICE
        } else {
            types::MEMORY_READONLY_FOLDER_NOTICE
        })
    }

    /// Warning when `CLAUDE_CONFIG_DIR` starts with `~` (User tab only,
    /// not dismissible, CC 2.1.352).
    pub fn config_dir_tilde_notice(&self) -> Option<String> {
        if self.active != Scope::User || self.show_resolved {
            return None;
        }
        self.active_file()?
            .config_dir_tilde
            .as_ref()
            .map(types::tilde_notice_text)
    }

    /// Notice explaining why the editor opened read-only (unsupported encoding
    /// or `~` `CLAUDE_CONFIG_DIR`, CC 2.1.335 / CC 2.1.352).
    pub fn encoding_notice(&self) -> Option<String> {
        if !self.encoding_locked() || self.show_resolved {
            return None;
        }
        let f = self.active_file()?;
        Some(f.read_only_reason.clone().unwrap_or_else(|| {
            if f.scope == Scope::User && f.config_dir_tilde.is_some() {
                types::TILDE_READ_ONLY_REASON.to_owned()
            } else {
                format!(
                    "This file's encoding ({}) can't be saved without converting it, so it opens read-only.",
                    f.encoding_label.as_deref().unwrap_or("unknown")
                )
            }
        }))
    }

    /// Save's `disabled={!dirty || saving || encodingLocked}` (page.tsx:160).
    pub fn can_save(&self) -> bool {
        self.dirty && !self.saving && !self.encoding_locked()
    }

    /// `resolved?.totalChars ?? 0` (page.tsx:118).
    pub fn total_chars(&self) -> f64 {
        self.resolved.as_ref().map_or(0.0, |r| r.total_chars)
    }
}

/// A create form's fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Description,
    Filename,
    Body,
}

/// CreateMemoryForm (page.tsx:431-438) / CreateRuleForm (page.tsx:884).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateForm {
    /// Which form this is (a reopened form is a new one).
    pub id: u64,
    pub type_: MemoryType,
    pub name: String,
    pub description: String,
    pub filename: String,
    pub filename_dirty: bool,
    derived_key: (MemoryType, String),
    pub body: String,
    pub submitting: bool,
    pub error: Option<String>,
}

impl CreateForm {
    fn new(id: u64) -> CreateForm {
        CreateForm {
            id,
            type_: MemoryType::User,
            name: String::new(),
            description: String::new(),
            filename: String::new(),
            filename_dirty: false,
            derived_key: (MemoryType::User, String::new()),
            body: String::new(),
            submitting: false,
            error: None,
        }
    }

    /// The filename follows type and name until it is typed into
    /// (page.tsx:443-451): only once they change, so it starts empty.
    fn derive(&mut self) {
        let key = (self.type_, self.name.clone());
        if self.derived_key != key {
            if !self.filename_dirty {
                self.filename = types::derived_filename(self.type_, &self.name);
            }
            self.derived_key = key;
        }
    }

    /// `validFilename` (page.tsx:453).
    pub fn valid_filename(&self) -> bool {
        is_valid_filename(&self.filename)
    }

    /// CreateRuleForm's amber border and hint (page.tsx:919, :922): only a
    /// non-empty invalid name.
    pub fn filename_flagged(&self, section: Section) -> bool {
        match section {
            Section::Auto => !self.valid_filename(),
            Section::Rules => !self.filename.is_empty() && !self.valid_filename(),
        }
    }

    /// `canSubmit` (page.tsx:454, :890).
    pub fn can_submit(&self, section: Section) -> bool {
        if self.submitting || !self.valid_filename() {
            return false;
        }
        match section {
            Section::Auto => {
                !js::trim(&self.name).is_empty() && !js::trim(&self.description).is_empty()
            }
            Section::Rules => true,
        }
    }
}

/// EditMemoryForm (page.tsx:606-613) / EditRuleForm (page.tsx:976-979),
/// seeded once from the read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditForm {
    pub id: u64,
    pub filename: String,
    pub raw: String,
    /// The memory file's frontmatter (`None` for a rule, or a memory file
    /// that doesn't parse).
    pub parsed: Option<Parsed>,
    pub type_: MemoryType,
    pub description: String,
    pub body: String,
    pub submitting: bool,
    pub deleting: bool,
    pub error: Option<String>,
    /// CC 2.1.347 — save refused because the file changed on disk since it was
    /// opened. Shown with a Reload action instead of `error`.
    pub conflict: Option<String>,
    /// What the save under way sent.
    sent: Option<(MemoryType, String, String)>,
    /// Typed on while it was saved: Save waits for the file's new text.
    rebasing: bool,
}

impl EditForm {
    fn new(id: u64, section: Section, filename: &str, raw: &str) -> EditForm {
        let parsed = match section {
            Section::Auto => parse_frontmatter(raw),
            Section::Rules => None,
        };
        EditForm {
            id,
            filename: filename.to_owned(),
            raw: raw.to_owned(),
            type_: parsed.as_ref().map_or(MemoryType::User, |p| p.type_),
            description: parsed
                .as_ref()
                .map_or_else(String::new, |p| p.description.clone()),
            body: match (section, &parsed) {
                (Section::Rules, _) => raw.to_owned(),
                (Section::Auto, Some(p)) => p.body.clone(),
                (Section::Auto, None) => String::new(),
            },
            parsed,
            submitting: false,
            deleting: false,
            error: None,
            conflict: None,
            sent: None,
            rebasing: false,
        }
    }

    fn fields(&self) -> (MemoryType, String, String) {
        (self.type_, self.description.clone(), self.body.clone())
    }

    /// `dirty` (page.tsx:628, :981).
    pub fn dirty(&self, section: Section) -> bool {
        match (section, &self.parsed) {
            (Section::Rules, _) => self.body != self.raw,
            (Section::Auto, Some(p)) => {
                self.type_ != p.type_ || self.description != p.description || self.body != p.body
            }
            (Section::Auto, None) => false,
        }
    }

    /// Save's `disabled={!dirty || submitting}`.
    pub fn can_save(&self, section: Section) -> bool {
        self.dirty(section) && !self.submitting && !self.rebasing
    }

    /// Delete's `disabled={deleting || submitting}`.
    pub fn can_delete(&self) -> bool {
        !self.deleting && !self.submitting
    }

    /// The changed fields (page.tsx:635-639), plus `expected_modified_ms` for
    /// auto-memory saves (CC 2.1.347).
    fn patch(&self, section: Section, expected_modified_ms: Option<f64>) -> Option<Patch> {
        match (section, &self.parsed) {
            (Section::Rules, _) => Some(Patch::Rule {
                body: self.body.clone(),
            }),
            (Section::Auto, Some(p)) => {
                let type_ = (self.type_ != p.type_).then_some(self.type_);
                let description =
                    (self.description != p.description).then(|| self.description.clone());
                let body = (self.body != p.body).then(|| self.body.clone());
                if type_.is_none() && description.is_none() && body.is_none() {
                    return None;
                }
                Some(Patch::Memory {
                    type_,
                    description,
                    body,
                    expected_modified_ms,
                })
            }
            (Section::Auto, None) => None,
        }
    }
}

/// AutoMemorySection's / RulesSection's state (page.tsx:258-265,
/// :753-763) and its hook's.
#[derive(Clone, Debug, PartialEq)]
pub struct Files {
    pub kind: Kind,
    pub mount: u64,
    pub dir: Option<String>,
    pub files: Vec<MdFile>,
    /// `useState(true)`.
    pub loading: bool,
    pub error: Option<String>,
    pub active: Option<String>,
    /// The open file's text; `None` while it loads.
    pub content: Option<String>,
    /// The open auto-memory file's mtime when loaded (CC 2.1.347).
    pub modified_ms: Option<f64>,
    pub reload_key: u64,
    pub create: Option<CreateForm>,
    pub edit: Option<EditForm>,
    list_read: u64,
    /// The deletes under way: the form that asked, and its file.
    deletes: Vec<(u64, String)>,
}

impl Files {
    fn new(kind: Kind, mount: u64) -> Files {
        Files {
            kind,
            mount,
            dir: None,
            files: Vec::new(),
            loading: true,
            error: None,
            active: None,
            content: None,
            modified_ms: None,
            reload_key: 0,
            create: None,
            edit: None,
            list_read: 0,
            deletes: Vec::new(),
        }
    }

    fn section(&self) -> Section {
        match self.kind {
            Kind::Auto => Section::Auto,
            Kind::Rules(_) => Section::Rules,
        }
    }

    /// The open file, when its form has unsaved text.
    pub fn unsaved(&self) -> Option<&str> {
        let e = (self.edit.as_ref()).filter(|e| e.dirty(self.section()))?;
        Some(&e.filename)
    }

    /// The create form's file, when something is typed in it.
    fn unsaved_new(&self) -> Option<String> {
        let c = self.create.as_ref()?;
        let typed = [&c.name, &c.description, &c.filename, &c.body];
        let some = typed.iter().any(|t| !js::trim(t).is_empty());
        some.then(|| match c.filename.as_str() {
            "" => "the new file".to_owned(),
            name => name.to_owned(),
        })
    }

    /// Nothing waits for an answer any more. Whether the open file is read
    /// again: unsaved text stays over the file it was typed over, so that a
    /// change made meanwhile still shows as a conflict.
    fn resume(&mut self) -> bool {
        let saving = self.edit.as_ref().is_some_and(|e| e.submitting);
        let read = saving || self.unsaved().is_none();
        self.deletes.clear();
        if let Some(c) = self.create.as_mut() {
            c.submitting = false;
        }
        if let Some(e) = self.edit.as_mut() {
            (e.submitting, e.deleting, e.rebasing) = (false, false, false);
        }
        read
    }

    /// The hook reads (`ready`, useRules.ts:27; `if (!cwd)`,
    /// useAutoMemory.ts:18).
    fn ready(&self, cwd: &str) -> bool {
        match self.kind {
            Kind::Auto | Kind::Rules(types::RuleScope::Project) => !cwd.is_empty(),
            Kind::Rules(types::RuleScope::User) => true,
        }
    }
}

/// Whether `form` is the one shown.
fn is_form(f: &Files, form: u64) -> bool {
    f.edit.as_ref().is_some_and(|e| e.id == form)
}

/// What action a `confirm()` dialog guards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmKind {
    Delete,
    Reload,
    /// Unsaved text is about to be replaced.
    Discard,
}

/// What an answered [`ConfirmKind::Discard`] goes on to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Tab(Scope),
    Side(IaScope),
    File(Section, String),
}

/// The `confirm()` over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub kind: ConfirmKind,
    pub section: Section,
    pub mount: u64,
    pub form: u64,
    pub filename: String,
    pub message: String,
    /// The root it was asked over: the browser's `confirm()` blocks the
    /// page, so the delete goes there even when the root moves under the
    /// dialog (U21p6i4).
    pub cwd: String,
    pub next: Option<Next>,
}

/// What the page asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// Both CLAUDE.md reads, answered through
    /// [`MemoryPage::claude_md_settled`].
    ReadClaudeMd { mount: u64, read: u64, cwd: String },
    /// `PUT /api/claudemd`, answered through [`MemoryPage::claude_md_saved`].
    SaveClaudeMd {
        mount: u64,
        scope: Scope,
        cwd: String,
        content: String,
    },
    /// A list, answered through [`MemoryPage::list_settled`].
    List {
        section: Section,
        mount: u64,
        read: u64,
        kind: Kind,
        cwd: String,
    },
    /// One file, answered through [`MemoryPage::read_settled`] with the
    /// same `cwd`.
    Read {
        section: Section,
        mount: u64,
        reload_key: u64,
        kind: Kind,
        cwd: String,
        name: String,
    },
    /// A create, answered through [`MemoryPage::create_settled`].
    Create {
        section: Section,
        mount: u64,
        form: u64,
        kind: Kind,
        cwd: String,
        file: NewFile,
    },
    /// An update, answered through [`MemoryPage::update_settled`].
    Update {
        section: Section,
        mount: u64,
        form: u64,
        kind: Kind,
        cwd: String,
        filename: String,
        patch: Patch,
    },
    /// A delete, answered through [`MemoryPage::delete_settled`].
    Delete {
        section: Section,
        mount: u64,
        form: u64,
        kind: Kind,
        cwd: String,
        filename: String,
    },
    /// `<Link href="/">` (the header's "Chat").
    Navigate(String),
    /// Persist dismissal of the `CLAUDE_CONFIG_DIR` stranded-defaults notice
    /// for this config folder (`useConfigDirNotice.ts`, CC 2.1.349).
    DismissConfigDirNotice(String),
}

/// The page's state (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct MemoryPage {
    cwd: String,
    pub ia_scope: IaScope,
    pub query: String,
    pub claude_md: ClaudeMd,
    pub auto: Files,
    pub rules: Files,
    pub confirm: Option<Confirm>,
    /// The `configDirDisplay` value for which the stranded-defaults notice was
    /// dismissed (`useConfigDirNotice.ts`).
    pub dismissed_config_dir: Option<String>,
    ids: u64,
}

impl MemoryPage {
    /// The page mounted over `cwd` (the active workspace's root, `""` for
    /// none), and its first reads.
    pub fn mount(cwd: &str) -> (MemoryPage, Vec<Out>) {
        let ia = IaScope::Workspace;
        let mut page = MemoryPage {
            cwd: cwd.to_owned(),
            ia_scope: ia,
            query: String::new(),
            claude_md: ClaudeMd::new(1, ia),
            auto: Files::new(Kind::Auto, 2),
            rules: Files::new(Kind::Rules(ia.rule_scope()), 3),
            confirm: None,
            dismissed_config_dir: None,
            ids: 3,
        };
        let mut outs = page.read_claude_md();
        outs.extend(page.read_list(Section::Auto));
        outs.extend(page.read_list(Section::Rules));
        (page, outs)
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// `useActiveCwd()` changed under the mounted page: the workspace's
    /// root moved (another client's save, another window's move), and the
    /// page stays, as the TS's does once `useWorkspaces`' re-read lands
    /// (U21p6i4). The `[cwd]` reads run again, in the sections' order and
    /// with no "loading…": both CLAUDE.md reads, the auto-memory list and
    /// its open file, the rules list and its open file. The earlier reads
    /// in flight are dropped. Everything else stays. The same root does
    /// nothing.
    pub fn set_cwd(&mut self, cwd: &str) -> Vec<Out> {
        if self.cwd == cwd {
            return Vec::new();
        }
        self.cwd = cwd.to_owned();
        // The new root's file: what was typed was for the old one's.
        self.claude_md.seeded = false;
        let mut outs = self.read_claude_md();
        for section in [Section::Auto, Section::Rules] {
            outs.extend(self.read_list(section));
            outs.extend(self.read_active(section));
        }
        outs
    }

    /// The files with unsaved text.
    pub fn unsaved(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.claude_md.dirty {
            let file = self.claude_md.active_file();
            let path = file.and_then(ScopeFile::shown_path).unwrap_or("CLAUDE.md");
            out.push(path.to_owned());
        }
        for f in [&self.auto, &self.rules] {
            out.extend(f.unsaved().map(str::to_owned));
            out.extend(f.unsaved_new());
        }
        out
    }

    /// The page again, as it was left with unsaved text: what it waited for
    /// is gone, and everything is read again under the text.
    pub fn resume(&mut self, cwd: &str) -> Vec<Out> {
        self.cwd = cwd.to_owned();
        self.confirm = None;
        self.claude_md.saving = false;
        let mut outs = self.read_claude_md();
        for section in [Section::Auto, Section::Rules] {
            let read = self.files_mut(section).resume();
            outs.extend(self.read_list(section));
            if read {
                outs.extend(self.read_active(section));
            }
        }
        outs
    }

    /// Whether `next` has to wait for an answer: it would replace the unsaved
    /// text of `files`.
    fn ask_discard(&mut self, files: Vec<String>, section: Section, next: Next) -> bool {
        if files.is_empty() {
            return false;
        }
        self.confirm = Some(Confirm {
            kind: ConfirmKind::Discard,
            section,
            mount: self.files(section).mount,
            form: 0,
            filename: String::new(),
            message: claudius_dialog::discard_question(&files),
            cwd: self.cwd.clone(),
            next: Some(next),
        });
        true
    }

    fn next_id(&mut self) -> u64 {
        self.ids += 1;
        self.ids
    }

    pub fn files(&self, section: Section) -> &Files {
        match section {
            Section::Auto => &self.auto,
            Section::Rules => &self.rules,
        }
    }

    fn files_mut(&mut self, section: Section) -> &mut Files {
        match section {
            Section::Auto => &mut self.auto,
            Section::Rules => &mut self.rules,
        }
    }

    // ---- the header ---------------------------------------------------------

    /// The scope toggle: the CLAUDE.md and Rules sections remount and read
    /// again.
    pub fn set_ia_scope(&mut self, side: IaScope) -> Vec<Out> {
        if self.ia_scope == side {
            return Vec::new();
        }
        let mut lost = self.unsaved();
        let auto = (self.auto.unsaved().map(str::to_owned).into_iter())
            .chain(self.auto.unsaved_new())
            .collect::<Vec<_>>();
        lost.retain(|f| !auto.contains(f));
        if self.ask_discard(lost, Section::Rules, Next::Side(side)) {
            return Vec::new();
        }
        self.go_to_side(side)
    }

    fn go_to_side(&mut self, side: IaScope) -> Vec<Out> {
        self.ia_scope = side;
        let cm = self.next_id();
        self.claude_md = ClaudeMd::new(cm, side);
        let rm = self.next_id();
        self.rules = Files::new(Kind::Rules(side.rule_scope()), rm);
        let mut outs = self.read_claude_md();
        outs.extend(self.read_list(Section::Rules));
        outs
    }

    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_owned();
    }

    /// `query.trim().toLowerCase()` (page.tsx:259).
    pub fn q(&self) -> String {
        js_string::to_lower(js::trim(&self.query))
    }

    /// The header's "Chat" (`<Link href="/">`).
    pub fn chat_link(&mut self) -> Vec<Out> {
        vec![Out::Navigate("/".into())]
    }

    // ---- CLAUDE.md --------------------------------------------------------------

    fn read_claude_md(&mut self) -> Vec<Out> {
        if self.cwd.is_empty() {
            return Vec::new();
        }
        self.claude_md.read += 1;
        vec![Out::ReadClaudeMd {
            mount: self.claude_md.mount,
            read: self.claude_md.read,
            cwd: self.cwd.clone(),
        }]
    }

    /// `refresh()` (useClaudeMd.ts:72): "Loading…" and both reads again.
    fn refresh_claude_md(&mut self) -> Vec<Out> {
        self.claude_md.loading = true;
        self.read_claude_md()
    }

    /// Both reads landed (useClaudeMd.ts:57-68); an earlier read's answer
    /// is dropped (its `AbortController`).
    pub fn claude_md_settled(
        &mut self,
        mount: u64,
        read: u64,
        reply: Result<ClaudeMdRead, String>,
    ) -> Vec<Out> {
        let cm = &mut self.claude_md;
        if cm.mount != mount || cm.read != read {
            return Vec::new();
        }
        match reply {
            Ok(r) => {
                cm.scopes = r.scopes;
                if let Some(resolved) = r.resolved {
                    cm.resolved = Some(resolved);
                }
                cm.error = None;
            }
            Err(e) => cm.error = Some(e),
        }
        cm.loading = false;
        cm.rebase();
        cm.seeded |= !cm.scopes.is_empty();
        Vec::new()
    }

    /// A tab (page.tsx:128). Over another tab's unsaved text it asks first.
    pub fn select_scope(&mut self, scope: Scope) {
        if self.claude_md.active != scope && self.claude_md.dirty {
            let file = self.claude_md.active_path_display();
            self.ask_discard(vec![file], Section::Rules, Next::Tab(scope));
            return;
        }
        self.go_to_tab(scope);
    }

    fn go_to_tab(&mut self, scope: Scope) {
        self.claude_md.active = scope;
        self.claude_md.reseed();
    }

    /// Resolved / Editor (page.tsx:149).
    pub fn toggle_resolved(&mut self) {
        self.claude_md.show_resolved = !self.claude_md.show_resolved;
    }

    /// Syncs the persisted `CLAUDE_CONFIG_DIR` notice dismissal (`useConfigDirNotice.ts`).
    pub fn set_dismissed_config_dir(&mut self, dir: Option<String>) {
        self.dismissed_config_dir = dir;
    }

    /// The `~`-relative config folder label for the User scope (CC 2.1.349).
    pub fn config_dir_label(&self) -> Option<String> {
        self.claude_md
            .file(Scope::User)
            .and_then(ScopeFile::config_dir_label)
    }

    /// Notice when `CLAUDE_CONFIG_DIR` strands `~/.claude` instructions (User
    /// tab only, one-time dismissible per config folder, suppressed when the
    /// `~` warning is active, CC 2.1.349 / CC 2.1.352).
    pub fn stranded_config_dir_notice(&self) -> Option<String> {
        if self.claude_md.active != Scope::User || self.claude_md.show_resolved {
            return None;
        }
        let user = self.claude_md.file(Scope::User)?;
        if user.config_dir_tilde.is_some() || user.stranded_defaults.is_empty() {
            return None;
        }
        let label = user.config_dir_label().unwrap_or_default();
        if !label.is_empty() && self.dismissed_config_dir.as_deref() == Some(label.as_str()) {
            return None;
        }
        Some(types::stranded_notice_text(&user.stranded_defaults, &label))
    }

    /// Dismisses the stranded-defaults notice for the current config folder
    /// (CC 2.1.349).
    pub fn dismiss_config_dir_notice(&mut self) -> Vec<Out> {
        let Some(dir) = self.config_dir_label() else {
            return Vec::new();
        };
        self.dismissed_config_dir = Some(dir.clone());
        vec![Out::DismissConfigDirNotice(dir)]
    }

    /// The textarea's `onChange` (page.tsx:210). Ignored when read-only locked.
    pub fn edit_draft(&mut self, text: &str) {
        if self.claude_md.encoding_locked() {
            return;
        }
        self.claude_md.draft = text.to_owned();
        self.claude_md.dirty = true;
    }

    /// Save (page.tsx:105, `save` useClaudeMd.ts:77).
    pub fn save_claude_md(&mut self) -> Vec<Out> {
        if !self.claude_md.can_save() {
            return Vec::new();
        }
        let cm = &mut self.claude_md;
        cm.saving = true;
        cm.sent = Some((cm.active, cm.draft.clone()));
        cm.save_error = None;
        if self.cwd.is_empty() {
            let mount = cm.mount;
            return self.claude_md_saved(
                mount,
                Reply::Failed {
                    status: 0,
                    error: "no cwd".into(),
                },
            );
        }
        vec![Out::SaveClaudeMd {
            mount: cm.mount,
            scope: cm.active,
            cwd: self.cwd.clone(),
            content: cm.draft.clone(),
        }]
    }

    /// The `PUT` answered (page.tsx:109-114): ok re-reads and clears dirty,
    /// a refusal keeps the draft dirty and says why.
    pub fn claude_md_saved(&mut self, mount: u64, reply: Reply) -> Vec<Out> {
        if self.claude_md.mount != mount {
            return Vec::new();
        }
        self.claude_md.saving = false;
        match reply {
            Reply::Ok(()) => {
                let cm = &mut self.claude_md;
                let sent = cm.sent.take();
                // Typed on, or another tab by now: the text isn't saved, and
                // it stays on screen while the files are read again.
                if let Some((tab, text)) = sent
                    && cm.dirty
                    && (tab != cm.active || text != cm.draft)
                {
                    if tab == cm.active {
                        cm.seed_key.1 = text;
                    }
                    return self.read_claude_md();
                }
                cm.dirty = false;
                self.refresh_claude_md()
            }
            Reply::Stale(error) | Reply::Failed { error, .. } | Reply::Rejected(error) => {
                self.claude_md.save_error = Some(error);
                Vec::new()
            }
        }
    }

    // ---- the file sections ------------------------------------------------------

    fn read_list(&mut self, section: Section) -> Vec<Out> {
        let cwd = self.cwd.clone();
        let f = self.files_mut(section);
        if !f.ready(&cwd) {
            return Vec::new();
        }
        f.list_read += 1;
        vec![Out::List {
            section,
            mount: f.mount,
            read: f.list_read,
            kind: f.kind,
            cwd,
        }]
    }

    /// The hook's `refresh()`: "loading…" and the list again.
    fn refresh_list(&mut self, section: Section) -> Vec<Out> {
        self.files_mut(section).loading = true;
        self.read_list(section)
    }

    /// A list landed (useAutoMemory.ts:26-37); an earlier read's answer is
    /// dropped.
    pub fn list_settled(
        &mut self,
        section: Section,
        mount: u64,
        read: u64,
        reply: Result<Listing, String>,
    ) -> Vec<Out> {
        let f = self.files_mut(section);
        if f.mount != mount || f.list_read != read {
            return Vec::new();
        }
        match reply {
            Ok(l) => {
                f.dir = l.dir;
                f.files = l.files;
                f.error = None;
            }
            Err(e) => f.error = Some(e),
        }
        f.loading = false;
        Vec::new()
    }

    /// The list's rows under the search (page.tsx:260, :758).
    pub fn shown(&self, section: Section) -> Vec<&MdFile> {
        let q = self.q();
        let files = &self.files(section).files;
        if q.is_empty() {
            files.iter().collect()
        } else {
            files
                .iter()
                .filter(|f| types::name_matches(&f.name, &q))
                .collect()
        }
    }

    /// An emptied list's line (page.tsx:332, :813).
    pub fn empty_line(&self, section: Section) -> &'static str {
        match (self.q().is_empty(), section) {
            (false, _) => "No matches.",
            (true, Section::Auto) => "No memory files.",
            (true, Section::Rules) => "No rule files.",
        }
    }

    /// The `readFile` effect (`[active, readFile, reloadKey]`,
    /// page.tsx:277).
    fn read_active(&mut self, section: Section) -> Vec<Out> {
        let cwd = self.cwd.clone();
        let f = self.files(section);
        let Some(name) = f.active.clone() else {
            return Vec::new();
        };
        if !f.ready(&cwd) {
            // `readFile` answers null: "Loading…" stays.
            return Vec::new();
        }
        vec![Out::Read {
            section,
            mount: f.mount,
            reload_key: f.reload_key,
            kind: f.kind,
            cwd,
            name,
        }]
    }

    /// Opens `name`, a row's click (page.tsx:338): another file clears the
    /// shown one first, the same one changes nothing. Over another file's
    /// unsaved text it asks first.
    pub fn select_file(&mut self, section: Section, name: &str) -> Vec<Out> {
        let f = self.files(section);
        if f.active.as_deref() == Some(name) {
            return Vec::new();
        }
        let lost = f.unsaved().map(str::to_owned).into_iter().collect();
        if self.ask_discard(lost, section, Next::File(section, name.to_owned())) {
            return Vec::new();
        }
        self.open_file(section, name)
    }

    fn open_file(&mut self, section: Section, name: &str) -> Vec<Out> {
        let f = self.files_mut(section);
        f.content = None;
        f.modified_ms = None;
        f.edit = None;
        f.active = Some(name.to_owned());
        self.read_active(section)
    }

    /// A read over `cwd` landed: its text (and mtime for auto-memory), and the
    /// edit form seeded from it. A read for a file no longer open, or before
    /// the last save/reload, is dropped (CC 2.1.347), and so is one over a root
    /// the page has left (U21p6i4).
    ///
    /// A read that lands while the file shows (a new root's, U21p6i4) is
    /// `setContent` under a mounted form, keyed by the file and
    /// `reloadKey` (page.tsx:362, :839): the form keeps its fields and
    /// follows the new `raw`; `null` unmounts it into "Loading…".
    pub fn read_settled(
        &mut self,
        section: Section,
        mount: u64,
        cwd: &str,
        name: &str,
        reload_key: u64,
        read: Option<FileRead>,
    ) -> Vec<Out> {
        let id = self.next_id();
        if cwd != self.cwd {
            return Vec::new();
        }
        let f = self.files_mut(section);
        if f.mount != mount || f.active.as_deref() != Some(name) || f.reload_key != reload_key {
            return Vec::new();
        }
        let Some(FileRead {
            content: raw,
            modified_ms,
        }) = read
        else {
            // Unsaved text stays, though its file can't be read now.
            if f.unsaved().is_some() {
                if let Some(e) = f.edit.as_mut() {
                    e.rebasing = false;
                }
                return Vec::new();
            }
            f.content = None;
            f.modified_ms = None;
            f.edit = None;
            return Vec::new();
        };
        f.modified_ms = modified_ms;
        let shown = f.content.is_some();
        match f.edit.as_mut().filter(|_| shown) {
            Some(e) => {
                e.parsed = match section {
                    Section::Auto => parse_frontmatter(&raw),
                    Section::Rules => None,
                };
                e.raw = raw.clone();
                e.rebasing = false;
            }
            None => {
                f.edit = (section == Section::Rules || name != MEMORY_INDEX)
                    .then(|| EditForm::new(id, section, name, &raw));
            }
        }
        f.content = Some(raw);
        Vec::new()
    }

    // -- create

    /// The header's `+` / `×` (page.tsx:301, :783): auto-memory's `+` is
    /// disabled while its list loads.
    pub fn can_toggle_create(&self, section: Section) -> bool {
        let f = self.files(section);
        match section {
            Section::Auto => f.create.is_some() || !f.loading,
            Section::Rules => true,
        }
    }

    pub fn toggle_create(&mut self, section: Section) {
        if !self.can_toggle_create(section) {
            return;
        }
        let id = self.next_id();
        let f = self.files_mut(section);
        f.create = match f.create {
            Some(_) => None,
            None => Some(CreateForm::new(id)),
        };
    }

    /// The form's Cancel.
    pub fn cancel_create(&mut self, section: Section) {
        self.files_mut(section).create = None;
    }

    /// The create memory form's `<select>`.
    pub fn set_create_type(&mut self, t: MemoryType) {
        if let Some(c) = self.auto.create.as_mut() {
            c.type_ = t;
            c.derive();
        }
    }

    /// Typing into a create form's field.
    pub fn set_create_field(&mut self, section: Section, field: Field, value: &str) {
        let Some(c) = self.files_mut(section).create.as_mut() else {
            return;
        };
        match field {
            Field::Name => c.name = value.to_owned(),
            Field::Description => c.description = value.to_owned(),
            Field::Filename => {
                if section == Section::Auto {
                    c.filename_dirty = true;
                }
                c.filename = value.to_owned();
            }
            Field::Body => c.body = value.to_owned(),
        }
        if section == Section::Auto {
            c.derive();
        }
    }

    /// Create (the form's `onSubmit`, page.tsx:456, :892).
    pub fn submit_create(&mut self, section: Section) -> Vec<Out> {
        let cwd = self.cwd.clone();
        let f = self.files_mut(section);
        let (kind, mount, ready) = (f.kind, f.mount, f.ready(&cwd));
        let Some(c) = f.create.as_mut() else {
            return Vec::new();
        };
        if !c.can_submit(section) {
            return Vec::new();
        }
        c.error = None;
        let file = match section {
            Section::Auto => NewFile::Memory {
                filename: c.filename.clone(),
                type_: c.type_,
                name: js::trim(&c.name).to_owned(),
                description: js::trim(&c.description).to_owned(),
                body: c.body.clone(),
            },
            Section::Rules => NewFile::Rule {
                filename: c.filename.clone(),
                body: c.body.clone(),
            },
        };
        let form = c.id;
        if !ready {
            // `{ ok: false, status: 0, error: "no cwd" | "not ready" }`.
            let error = match section {
                Section::Auto => "no cwd",
                Section::Rules => "not ready",
            };
            c.error = Some(format!("0: {error}"));
            return Vec::new();
        }
        c.submitting = true;
        vec![Out::Create {
            section,
            mount,
            form,
            kind,
            cwd,
            file,
        }]
    }

    /// The create answered (page.tsx:316-324, :797-805): ok closes the
    /// form and opens the file (the hook re-reads the list); a refusal
    /// shows `<status>: <error>` in the form.
    pub fn create_settled(
        &mut self,
        section: Section,
        mount: u64,
        form: u64,
        reply: Reply<Option<String>>,
    ) -> Vec<Out> {
        let f = self.files_mut(section);
        if f.mount != mount {
            return Vec::new();
        }
        if let Some(c) = f.create.as_mut().filter(|c| c.id == form) {
            c.submitting = false;
        }
        match reply {
            Reply::Ok(name) => {
                // A form opened again since isn't this one.
                if f.create.as_ref().is_some_and(|c| c.id == form) {
                    f.create = None;
                }
                // Unsaved text stays open; the new file is in the list.
                if f.unsaved().is_some() {
                    return self.refresh_list(section);
                }
                let changed = name != f.active;
                if changed {
                    f.content = None;
                    f.modified_ms = None;
                    f.edit = None;
                }
                f.active = name;
                let mut outs = self.refresh_list(section);
                if changed {
                    outs.extend(self.read_active(section));
                }
                outs
            }
            Reply::Stale(error) => {
                if let Some(c) = f.create.as_mut().filter(|c| c.id == form) {
                    c.error = Some(format!("409: {error}"));
                }
                Vec::new()
            }
            Reply::Failed { status, error } => {
                if let Some(c) = f.create.as_mut().filter(|c| c.id == form) {
                    c.error = Some(format!("{status}: {error}"));
                }
                Vec::new()
            }
            // A lost connection too: the TS shows nothing (GF764).
            Reply::Rejected(error) => {
                if let Some(c) = f.create.as_mut().filter(|c| c.id == form) {
                    c.error = Some(error);
                }
                Vec::new()
            }
        }
    }

    // -- edit

    /// The edit memory form's `<select>`.
    pub fn set_edit_type(&mut self, t: MemoryType) {
        if let Some(e) = self.auto.edit.as_mut() {
            e.type_ = t;
        }
    }

    /// Typing into an edit form's description or body.
    pub fn set_edit_field(&mut self, section: Section, field: Field, value: &str) {
        let Some(e) = self.files_mut(section).edit.as_mut() else {
            return;
        };
        match field {
            Field::Description => e.description = value.to_owned(),
            Field::Body => e.body = value.to_owned(),
            Field::Name | Field::Filename => {}
        }
    }

    /// Save (the edit form's `onSubmit`, page.tsx:631, :983).
    pub fn submit_edit(&mut self, section: Section) -> Vec<Out> {
        let cwd = self.cwd.clone();
        let f = self.files_mut(section);
        let (kind, mount, ready, expected_modified_ms) =
            (f.kind, f.mount, f.ready(&cwd), f.modified_ms);
        let Some(e) = f.edit.as_mut() else {
            return Vec::new();
        };
        if !e.can_save(section) {
            return Vec::new();
        }
        e.error = None;
        e.conflict = None;
        let Some(patch) = e.patch(section, expected_modified_ms) else {
            return Vec::new();
        };
        if !ready {
            let error = match section {
                Section::Auto => "no cwd",
                Section::Rules => "not ready",
            };
            e.error = Some(format!("0: {error}"));
            return Vec::new();
        }
        e.submitting = true;
        e.sent = Some(e.fields());
        vec![Out::Update {
            section,
            mount,
            form: e.id,
            kind,
            cwd,
            filename: e.filename.clone(),
            patch,
        }]
    }

    /// The update answered (page.tsx:375-383, :849-856): ok clears the
    /// shown text and reads it again (the hook re-reads the list too); a 409
    /// `stale` refusal shows the conflict banner with Reload (CC 2.1.347).
    pub fn update_settled(
        &mut self,
        section: Section,
        mount: u64,
        form: u64,
        reply: Reply,
    ) -> Vec<Out> {
        let f = self.files_mut(section);
        if f.mount != mount {
            return Vec::new();
        }
        if let Some(e) = f.edit.as_mut().filter(|e| e.id == form) {
            e.submitting = false;
        }
        match reply {
            Reply::Ok(()) => {
                // The open file, with unsaved text, is another one.
                if f.unsaved().is_some() && !is_form(f, form) {
                    return self.refresh_list(section);
                }
                f.reload_key += 1;
                let typed = (f.edit.as_mut()).is_some_and(|e| {
                    e.id == form && e.sent.take().is_some_and(|sent| sent != e.fields())
                });
                match f.edit.as_mut().filter(|_| typed) {
                    // Typed on: the text stays over the file's new one.
                    Some(e) => e.rebasing = true,
                    None => {
                        f.content = None;
                        f.modified_ms = None;
                        f.edit = None;
                    }
                }
                let mut outs = self.refresh_list(section);
                outs.extend(self.read_active(section));
                outs
            }
            Reply::Stale(error) => {
                if let Some(e) = f.edit.as_mut().filter(|e| e.id == form) {
                    e.conflict = Some(error);
                }
                Vec::new()
            }
            Reply::Failed { status, error } => {
                if let Some(e) = f.edit.as_mut().filter(|e| e.id == form) {
                    e.error = Some(format!("{status}: {error}"));
                }
                Vec::new()
            }
            // A lost connection too: the TS shows nothing (GF764).
            Reply::Rejected(error) => {
                if let Some(e) = f.edit.as_mut().filter(|e| e.id == form) {
                    e.error = Some(error);
                }
                Vec::new()
            }
        }
    }

    // -- conflict reload (CC 2.1.347)

    fn reload_auto_file(&mut self) -> Vec<Out> {
        let f = &mut self.auto;
        f.content = None;
        f.modified_ms = None;
        f.edit = None;
        f.reload_key += 1;
        let mut outs = self.read_active(Section::Auto);
        outs.extend(self.refresh_list(Section::Auto));
        outs
    }

    /// Reload from the stale-save conflict banner (CC 2.1.347): asks for
    /// confirmation first when the form has unsaved edits, else reloads at once.
    pub fn ask_reload_conflict(&mut self) -> Vec<Out> {
        let f = &self.auto;
        let Some(e) = f.edit.as_ref() else {
            return Vec::new();
        };
        if e.dirty(Section::Auto) {
            self.confirm = Some(Confirm {
                kind: ConfirmKind::Reload,
                section: Section::Auto,
                mount: f.mount,
                form: e.id,
                filename: e.filename.clone(),
                message: types::RELOAD_CONFIRM_MESSAGE.into(),
                cwd: self.cwd.clone(),
                next: None,
            });
            Vec::new()
        } else {
            self.reload_auto_file()
        }
    }

    // -- delete

    /// Delete (page.tsx:385, :858): clears any conflict/error and opens `confirm()`.
    pub fn ask_delete(&mut self, section: Section) {
        let cwd = self.cwd.clone();
        let f = self.files_mut(section);
        let Some(active) = f.active.clone() else {
            return;
        };
        let Some(e) = f.edit.as_mut().filter(|e| e.can_delete()) else {
            return;
        };
        e.error = None;
        e.conflict = None;
        self.confirm = Some(Confirm {
            kind: ConfirmKind::Delete,
            section,
            mount: f.mount,
            form: e.id,
            message: types::delete_message(&active),
            filename: active,
            cwd,
            next: None,
        });
    }

    /// The `confirm()`'s answer (delete or reload-after-conflict).
    pub fn answer_confirm(&mut self, ok: bool) -> Vec<Out> {
        let Some(c) = self.confirm.take() else {
            return Vec::new();
        };
        if !ok {
            return Vec::new();
        }
        match c.kind {
            ConfirmKind::Discard => match c.next {
                Some(Next::Tab(scope)) => {
                    self.claude_md.dirty = false;
                    self.go_to_tab(scope);
                    Vec::new()
                }
                Some(Next::Side(side)) => self.go_to_side(side),
                Some(Next::File(section, name)) => self.open_file(section, &name),
                None => Vec::new(),
            },
            ConfirmKind::Reload => {
                if self.auto.mount != c.mount {
                    return Vec::new();
                }
                self.reload_auto_file()
            }
            ConfirmKind::Delete => {
                let cwd = c.cwd;
                let f = self.files_mut(c.section);
                if f.mount != c.mount {
                    return Vec::new();
                }
                if !f.ready(&cwd) {
                    return Vec::new();
                }
                if let Some(e) = f.edit.as_mut().filter(|e| e.id == c.form) {
                    e.deleting = true;
                }
                f.deletes.push((c.form, c.filename.clone()));
                vec![Out::Delete {
                    section: c.section,
                    mount: c.mount,
                    form: c.form,
                    kind: f.kind,
                    cwd,
                    filename: c.filename,
                }]
            }
        }
    }

    /// Alias for [`MemoryPage::answer_confirm`] (kept for existing callers).
    pub fn answer_delete(&mut self, ok: bool) -> Vec<Out> {
        self.answer_confirm(ok)
    }

    /// The delete answered: ok closes the file (the hook re-reads the
    /// list); a refusal keeps it open, and an auto memory's form shows it
    /// (page.tsx:871, a rule's doesn't).
    pub fn delete_settled(
        &mut self,
        section: Section,
        mount: u64,
        form: u64,
        reply: Reply,
    ) -> Vec<Out> {
        let f = self.files_mut(section);
        if f.mount != mount {
            return Vec::new();
        }
        if let Some(e) = f.edit.as_mut().filter(|e| e.id == form) {
            e.deleting = false;
        }
        let asked = f.deletes.iter().position(|(id, _)| *id == form);
        let asked = asked.map(|i| f.deletes.remove(i).1);
        match reply {
            // Another file is open by now.
            Reply::Ok(()) if asked.is_some() && asked != f.active => self.refresh_list(section),
            Reply::Ok(()) => {
                f.active = None;
                f.content = None;
                f.modified_ms = None;
                f.edit = None;
                self.refresh_list(section)
            }
            Reply::Stale(_) | Reply::Failed { .. } if section == Section::Auto => {
                let error = match reply {
                    Reply::Failed { status, error } => format!("{status}: {error}"),
                    Reply::Stale(error) => format!("409: {error}"),
                    _ => return Vec::new(),
                };
                if let Some(e) = f.edit.as_mut().filter(|e| e.id == form) {
                    e.error = Some(error);
                }
                Vec::new()
            }
            Reply::Stale(_) | Reply::Failed { .. } | Reply::Rejected(_) => Vec::new(),
        }
    }
}
