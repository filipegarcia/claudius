//! The Workspace settings page (`app/[workspaceId]/workspace/page.tsx`) as
//! a pure model: the form state hydrated from the active workspace, the
//! dirty checks, the settings search, the commit-prefix preview, the
//! notification kinds, and Save / Delete as steps that ask the host for
//! requests ([`Out`]) and take their answers back. Every rule cites its
//! page.tsx line.

use claudius_agent::js;
use claudius_core::notifications_db::{
    ALL_NOTIFICATION_KINDS, DEFAULT_ENABLED_KINDS, OPT_IN_KINDS,
};
use claudius_git::commit_prefix::{compile_pattern, render_commit_prefix};
use claudius_git::types::CommitPrefixConfig;
use claudius_workspaces_ui::form::{IconKind, IconPicker, PendingImage};
use claudius_workspaces_ui::move_sessions::{
    MoveSessionsPreview, PreviewCounts, move_result, prompt_for,
};
use claudius_workspaces_ui::types::{Icon, PRESET_COLORS, WorkspaceInfo, derived_letter};
use serde_json::{Map, Value};

/// The default branch pattern (page.tsx:123).
pub const DEFAULT_BRANCH_PATTERN: &str = "{type}/{id}-{rest}";
/// The default template (page.tsx:124).
pub const DEFAULT_TEMPLATE: &str = "{type} #{id} - ";

/// `NOTIFICATION_KIND_LABELS` (page.tsx:35).
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "permission_request" => "Permission requested",
        "ask_user_question" => "Question asked",
        "plan_approval_request" => "Plan to approve",
        "session_error" => "Session error",
        "session_idle" => "Long task finished",
        "scheduled_run_finished" => "Scheduled job finished",
        _ => "",
    }
}

/// The kinds the "Trigger on" grid lists (page.tsx:845).
pub fn default_kinds() -> &'static [&'static str] {
    &DEFAULT_ENABLED_KINDS
}

/// The "Optional — off by default" kinds (page.tsx:875).
pub fn opt_in_kinds() -> &'static [&'static str] {
    &OPT_IN_KINDS
}

/// The search's keywords per section (page.tsx:375-380).
pub const IDENTITY_KEYWORDS: &str =
    "identity name root folder absolute path icon letter image color delete workspace";
pub const DEFAULTS_KEYWORDS: &str =
    "defaults for new chats model permission mode inherit accept edits plan bypass";
pub const COMMIT_KEYWORDS: &str = "commit message prefix branch pattern template git test";
pub const NOTIFY_KEYWORDS: &str = "notifications browser inbox click jump dismiss trigger permission requested question plan session error idle scheduled finished preview previews reply";

/// The unset permission mode's radio (page.tsx:669-670, CC 2.1.321): what
/// new chats get when the workspace sets no mode. It is not "Inherit":
/// Claudius always passes a mode and never reads `permissions.defaultMode`.
pub const MODE_UNSET_LABEL: &str = "Not set";
pub const MODE_UNSET_DESCRIPTION: &str =
    "New chats start in Default; settings.json defaultMode isn't used";

/// The pattern error line (page.tsx:156).
pub const PATTERN_ERROR: &str = "Pattern is empty or has duplicate placeholders.";

/// The active workspace as the page reads it (`useWorkspaces`' item).
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveWorkspace {
    pub info: WorkspaceInfo,
    /// `commitPrefix`, as stored (`None` when absent or not an object).
    pub commit_prefix: Option<Map<String, Value>>,
}

impl ActiveWorkspace {
    /// A store entry (`GET /api/workspaces` row).
    pub fn from_json(v: &Value) -> Option<ActiveWorkspace> {
        Some(ActiveWorkspace {
            info: WorkspaceInfo::from_json(v)?,
            commit_prefix: v.get("commitPrefix").and_then(Value::as_object).cloned(),
        })
    }

    pub fn id(&self) -> &str {
        &self.info.id
    }

    fn defaults(&self) -> Option<&Map<String, Value>> {
        self.info.defaults.as_ref()
    }

    /// `active.defaults?.<k>` as a string (`?? ""`).
    fn default_str(&self, k: &str) -> &str {
        self.defaults()
            .and_then(|d| d.get(k))
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    fn notifications(&self) -> Option<&Map<String, Value>> {
        self.defaults()
            .and_then(|d| d.get("notifications"))
            .and_then(Value::as_object)
    }

    /// `np?.enabled !== false` (page.tsx:131): on unless explicitly off.
    pub fn notify_enabled(&self) -> bool {
        self.notifications().and_then(|n| n.get("enabled")) != Some(&Value::Bool(false))
    }

    /// `np?.onClick ?? "jump"`.
    pub fn notify_on_click(&self) -> String {
        match self.notifications().and_then(|n| n.get("onClick")) {
            None | Some(Value::Null) => "jump".into(),
            v => js::to_string(v),
        }
    }

    /// `np?.showPreviews !== false` (CC 2.1.353): reply previews in "Claude
    /// finished a turn", on unless explicitly off.
    pub fn notify_show_previews(&self) -> bool {
        self.notifications().and_then(|n| n.get("showPreviews")) != Some(&Value::Bool(false))
    }

    /// `np?.enabledKinds` (`None`: absent, read as the defaults).
    pub fn enabled_kinds(&self) -> Option<Vec<String>> {
        self.notifications()
            .and_then(|n| n.get("enabledKinds"))
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|v| js::to_string(Some(v))).collect())
    }

    /// `active.commitPrefix?.enabled ?? false`.
    pub fn prefix_enabled(&self) -> bool {
        match self.commit_prefix.as_ref().and_then(|c| c.get("enabled")) {
            None | Some(Value::Null) => false,
            Some(v) => js::truthy(v),
        }
    }

    /// `active.commitPrefix?.<k> ?? fallback`.
    fn prefix_str(&self, k: &str, fallback: &str) -> String {
        match self.commit_prefix.as_ref().and_then(|c| c.get(k)) {
            None | Some(Value::Null) => fallback.into(),
            v => js::to_string(v),
        }
    }

    pub fn branch_pattern(&self) -> String {
        self.prefix_str("branchPattern", DEFAULT_BRANCH_PATTERN)
    }

    pub fn template(&self) -> String {
        self.prefix_str("template", DEFAULT_TEMPLATE)
    }
}

/// `updateKindSet` (page.tsx:964): toggles one kind, keeping the canonical
/// order (defaults first, opt-ins last).
pub fn update_kind_set(current: &[String], kind: &str, on: bool) -> Vec<String> {
    let mut set: Vec<&str> = current.iter().map(String::as_str).collect();
    if on {
        if !set.contains(&kind) {
            set.push(kind);
        }
    } else {
        set.retain(|k| *k != kind);
    }
    ALL_NOTIFICATION_KINDS
        .iter()
        .filter(|k| set.contains(k))
        .map(|k| (*k).to_owned())
        .collect()
}

/// `sameKindSet` (page.tsx:946): the same length and every kind of `b` in
/// `a` (`undefined` is the defaults).
pub fn same_kind_set(a: Option<&[String]>, b: &[String]) -> bool {
    let defaults: Vec<String> = DEFAULT_ENABLED_KINDS
        .iter()
        .map(|k| (*k).to_owned())
        .collect();
    let aa = a.unwrap_or(&defaults);
    if aa.len() != b.len() {
        return false;
    }
    b.iter().all(|k| aa.contains(k))
}

/// The "Resulting prefix" box (page.tsx:776-784).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrefixPreview {
    /// The rendered prefix.
    Prefix(String),
    /// "(branch doesn't match — no prefix)".
    NoMatch,
    /// "(enter a branch above)".
    Empty,
}

impl PrefixPreview {
    pub const NO_MATCH: &'static str = "(branch doesn\u{2019}t match \u{2014} no prefix)";
    pub const EMPTY: &'static str = "(enter a branch above)";
}

/// Which sections the search shows (page.tsx:373-381).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Visible {
    pub identity: bool,
    pub defaults: bool,
    pub commit: bool,
    pub notify: bool,
    /// "No settings match …".
    pub no_matches: bool,
}

/// What the page asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/workspaces/<id>/move-sessions`, then
    /// [`WorkspacePage::preview_settled`].
    Preview { id: String },
    /// `POST /api/workspaces/<id>/move-sessions` `{to}`, then
    /// [`WorkspacePage::move_settled`].
    Move { id: String, to: String },
    /// `update(id, patch)` (`PATCH /api/workspaces/<id>`), then
    /// [`WorkspacePage::update_settled`].
    Update { id: String, patch: Value },
    /// `POST /api/notifications/read-by-kind` for each kind, one after the
    /// other (best effort), then [`WorkspacePage::reads_settled`].
    ReadByKind {
        workspace_id: String,
        kinds: Vec<String>,
    },
    /// `uploadIcon(id, file)`, then [`WorkspacePage::upload_settled`].
    UploadIcon { id: String, bytes: Vec<u8> },
    /// `remove(id)` (`DELETE /api/workspaces/<id>`), then
    /// [`WorkspacePage::remove_settled`].
    Remove { id: String },
    /// `refresh()`: the workspace list changed, re-read it.
    Refresh,
    /// `router.push("/")` once the list is re-read (a deleted workspace).
    Deleted,
}

/// A save in flight: what `onSave`'s closure holds across its awaits.
#[derive(Clone, Debug, PartialEq)]
struct SaveRun {
    active: ActiveWorkspace,
    next_root: String,
    root_changed: bool,
    move_sessions: Option<bool>,
    /// `moveWarning` (page.tsx:184).
    move_warning: Option<String>,
    patch: Value,
    removed: Vec<String>,
}

/// The text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    /// "Search settings".
    Search,
    Name,
    Root,
    Letter,
    Model,
    Pattern,
    Template,
    /// "Test against a branch".
    Sample,
}

impl Field {
    pub const ALL: [Field; 8] = [
        Field::Search,
        Field::Name,
        Field::Root,
        Field::Letter,
        Field::Model,
        Field::Pattern,
        Field::Template,
        Field::Sample,
    ];

    /// The input's placeholder (page.tsx).
    pub fn placeholder(self) -> &'static str {
        match self {
            Field::Search => "Search settings",
            Field::Name => "Claudius",
            Field::Root => "/Users/you/projects/claudius",
            Field::Letter => "",
            Field::Model => "(inherit machine default)",
            Field::Pattern => DEFAULT_BRANCH_PATTERN,
            Field::Template => DEFAULT_TEMPLATE,
            Field::Sample => "feat/4715-add-search-filter",
        }
    }

    /// The test selector's suffix.
    pub fn slug(self) -> &'static str {
        match self {
            Field::Search => "search",
            Field::Name => "name",
            Field::Root => "root",
            Field::Letter => "letter",
            Field::Model => "model",
            Field::Pattern => "pattern",
            Field::Template => "template",
            Field::Sample => "sample",
        }
    }
}

/// The page (see the module docs). Fields are the TS state's.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspacePage {
    /// `active`: the route's workspace, as the list holds it.
    pub active: Option<ActiveWorkspace>,
    hydrated_for: Option<String>,
    /// Bumped on each hydrate: the view refills its fields.
    pub hydrations: u64,
    pub name: String,
    pub root_path: String,
    pub show_picker: bool,
    /// `iconKind`, `letter`, `color`, `pendingImage`.
    pub icon: IconPicker,
    pub model: String,
    /// `""` or a permission mode.
    pub mode: String,
    pub saving: bool,
    pub saved_tick: u64,
    pub error: Option<String>,
    pub move_prompt: Option<MoveSessionsPreview>,
    pub query: String,
    pub prefix_enabled: bool,
    pub branch_pattern: String,
    pub template: String,
    pub sample_branch: String,
    pub notify_enabled: bool,
    /// `"jump"` or `"dismiss"`.
    pub notify_on_click: String,
    pub notify_kinds: Vec<String>,
    /// "Show previews in notifications" (CC 2.1.353, `notifyShowPreviews`).
    pub notify_show_previews: bool,
    /// The delete `confirm()` is up.
    pub confirm_delete: bool,
    save: Option<SaveRun>,
}

impl Default for WorkspacePage {
    fn default() -> Self {
        WorkspacePage {
            active: None,
            hydrated_for: None,
            hydrations: 0,
            name: String::new(),
            root_path: String::new(),
            show_picker: false,
            icon: IconPicker {
                kind: IconKind::Letter,
                letter: "C".into(),
                color: PRESET_COLORS[0].into(),
                pending: None,
                has_current_image: false,
            },
            model: String::new(),
            mode: String::new(),
            saving: false,
            saved_tick: 0,
            error: None,
            move_prompt: None,
            query: String::new(),
            prefix_enabled: false,
            branch_pattern: String::new(),
            template: String::new(),
            sample_branch: String::new(),
            notify_enabled: false,
            notify_on_click: "jump".into(),
            notify_kinds: DEFAULT_ENABLED_KINDS
                .iter()
                .map(|k| (*k).to_owned())
                .collect(),
            notify_show_previews: true,
            confirm_delete: false,
            save: None,
        }
    }
}

impl WorkspacePage {
    pub fn new() -> Self {
        Self::default()
    }

    /// The list answered (or changed): the active workspace. A new one
    /// re-fills the form (page.tsx:101-134); the same one only moves the
    /// dirty checks' baseline.
    pub fn set_active(&mut self, active: Option<ActiveWorkspace>) {
        self.active = active;
        let Some(a) = self.active.clone() else {
            return;
        };
        if self.hydrated_for.as_deref() == Some(a.id()) {
            return;
        }
        self.hydrated_for = Some(a.id().to_owned());
        self.hydrations += 1;
        self.name = a.info.name.clone();
        self.root_path = a.info.root_path.clone();
        self.icon = match &a.info.icon {
            Icon::Letter { letter, color } => IconPicker {
                kind: IconKind::Letter,
                letter: letter.clone(),
                color: color.clone(),
                pending: None,
                has_current_image: false,
            },
            // Image workspaces keep a letter / color default so toggling
            // back to "letter" doesn't preview an empty swatch.
            Icon::Image { .. } | Icon::Other(_) => IconPicker {
                kind: IconKind::Image,
                letter: derived_letter(&a.info.name, "C"),
                color: PRESET_COLORS[0].into(),
                pending: None,
                has_current_image: a.info.icon.is_image(),
            },
        };
        self.model = a.default_str("model").to_owned();
        self.mode = a.default_str("permissionMode").to_owned();
        self.prefix_enabled = a.prefix_enabled();
        self.branch_pattern = a.branch_pattern();
        self.template = a.template();
        self.notify_enabled = a.notify_enabled();
        self.notify_on_click = a.notify_on_click();
        self.notify_kinds = a.enabled_kinds().unwrap_or_else(|| {
            DEFAULT_ENABLED_KINDS
                .iter()
                .map(|k| (*k).to_owned())
                .collect()
        });
        self.notify_show_previews = a.notify_show_previews();
    }

    /// The workspace the form was last filled for (`hydratedFor`,
    /// page.tsx:101-102): the page's own, kept while the list loads.
    pub fn hydrated_for(&self) -> Option<&str> {
        self.hydrated_for.as_deref()
    }

    /// Types into a field (`onChange`).
    pub fn set_field(&mut self, field: Field, text: &str) {
        let t = text.to_owned();
        match field {
            Field::Search => self.query = t,
            Field::Name => self.name = t,
            Field::Root => self.root_path = t,
            Field::Letter => self.set_letter(text),
            Field::Model => self.model = t,
            Field::Pattern => self.branch_pattern = t,
            Field::Template => self.template = t,
            Field::Sample => self.sample_branch = t,
        }
    }

    /// A field's text, as the page holds it.
    pub fn field(&self, field: Field) -> &str {
        match field {
            Field::Search => &self.query,
            Field::Name => &self.name,
            Field::Root => &self.root_path,
            Field::Letter => &self.icon.letter,
            Field::Model => &self.model,
            Field::Pattern => &self.branch_pattern,
            Field::Template => &self.template,
            Field::Sample => &self.sample_branch,
        }
    }

    /// The letter field: `e.target.value.slice(0, 2)` (page.tsx:515).
    pub fn set_letter(&mut self, text: &str) {
        self.icon.set_letter(text);
    }

    /// `pickImageFile` (page.tsx:144).
    pub fn pick_image(&mut self, image: PendingImage) {
        self.icon.pick_image(image);
    }

    /// The pending preview's ✕ (page.tsx:565).
    pub fn remove_pending(&mut self) {
        self.icon.remove_pending();
    }

    /// The directory picker's pick (page.tsx:936).
    pub fn pick_root(&mut self, path: &str) {
        self.root_path = path.to_owned();
        self.show_picker = false;
    }

    /// A "Trigger on" checkbox.
    pub fn toggle_kind(&mut self, kind: &str, on: bool) {
        self.notify_kinds = update_kind_set(&self.notify_kinds, kind, on);
    }

    pub fn kind_checked(&self, kind: &str) -> bool {
        self.notify_kinds.iter().any(|k| k == kind)
    }

    // ---- the commit prefix ------------------------------------------------

    /// `patternError` (page.tsx:154).
    pub fn pattern_error(&self) -> Option<&'static str> {
        if js::trim(&self.branch_pattern).is_empty() {
            return None;
        }
        match compile_pattern(&self.branch_pattern) {
            Some(_) => None,
            None => Some(PATTERN_ERROR),
        }
    }

    /// `preview` (page.tsx:158) as the box shows it: the pattern and
    /// template as typed, always enabled.
    pub fn prefix_preview(&self) -> PrefixPreview {
        let config = CommitPrefixConfig {
            enabled: true,
            branch_pattern: self.branch_pattern.clone(),
            template: self.template.clone(),
        };
        let branch = (!self.sample_branch.is_empty()).then_some(self.sample_branch.as_str());
        match render_commit_prefix(branch, Some(&config)) {
            Some(p) => PrefixPreview::Prefix(p),
            None if !self.sample_branch.is_empty() => PrefixPreview::NoMatch,
            None => PrefixPreview::Empty,
        }
    }

    // ---- dirty ------------------------------------------------------------

    /// `prefixDirty` (page.tsx:334).
    pub fn prefix_dirty(&self) -> bool {
        let Some(a) = &self.active else {
            return false;
        };
        a.prefix_enabled() != self.prefix_enabled
            || a.branch_pattern() != self.branch_pattern
            || a.template() != self.template
    }

    /// `notifyDirty` (page.tsx:340).
    pub fn notify_dirty(&self) -> bool {
        let Some(a) = &self.active else {
            return false;
        };
        a.notify_enabled() != self.notify_enabled
            || a.notify_on_click() != self.notify_on_click
            || a.notify_show_previews() != self.notify_show_previews
            || !same_kind_set(a.enabled_kinds().as_deref(), &self.notify_kinds)
    }

    /// `identityDirty` (page.tsx:353).
    pub fn identity_dirty(&self) -> bool {
        let Some(a) = &self.active else {
            return false;
        };
        let kind_changed = (self.icon.kind == IconKind::Letter) != a.info.icon.is_letter();
        let letter_changed = match (&self.icon.kind, &a.info.icon) {
            (IconKind::Letter, Icon::Letter { letter, color }) => {
                &self.icon.letter != letter || &self.icon.color != color
            }
            _ => false,
        };
        js::trim(&self.name) != a.info.name
            || js::trim(&self.root_path) != a.info.root_path
            || kind_changed
            || letter_changed
            || self.icon.pending.is_some()
    }

    /// `dirty` (page.tsx:363).
    pub fn dirty(&self) -> bool {
        let Some(a) = &self.active else {
            return false;
        };
        self.identity_dirty()
            || js::trim(&self.model) != a.default_str("model")
            || self.mode != a.default_str("permissionMode")
            || self.prefix_dirty()
            || self.notify_dirty()
    }

    /// Save's `disabled` (page.tsx:908).
    pub fn save_disabled(&self) -> bool {
        !self.dirty() || self.saving
    }

    pub fn save_label(&self) -> &'static str {
        if self.saving {
            "Saving\u{2026}"
        } else {
            "Save"
        }
    }

    /// "Saved." (page.tsx:899).
    pub fn shows_saved(&self) -> bool {
        self.saved_tick > 0 && !self.dirty()
    }

    // ---- the search -------------------------------------------------------

    /// The sections the query shows (page.tsx:373).
    pub fn visible(&self) -> Visible {
        let q = js::trim(&self.query).to_lowercase();
        let show = |keywords: &str| q.is_empty() || keywords.to_lowercase().contains(&q);
        let (identity, defaults, commit, notify) = (
            show(IDENTITY_KEYWORDS),
            show(DEFAULTS_KEYWORDS),
            show(COMMIT_KEYWORDS),
            show(NOTIFY_KEYWORDS),
        );
        Visible {
            identity,
            defaults,
            commit,
            notify,
            no_matches: !q.is_empty() && !identity && !defaults && !commit && !notify,
        }
    }

    /// "No settings match “…”." (page.tsx:894), the query as typed.
    pub fn no_matches_text(&self) -> String {
        format!("No settings match \u{201c}{}\u{201d}.", self.query)
    }

    // ---- save -------------------------------------------------------------

    /// `onSave(moveSessions)` (page.tsx:168): `None` is a plain Save click
    /// (ask first when the root changed and has sessions), `Some(true)`
    /// moves them along, `Some(false)` leaves them behind.
    pub fn save(&mut self, move_sessions: Option<bool>) -> Vec<Out> {
        let Some(active) = self.active.clone() else {
            return Vec::new();
        };
        if js::trim(&self.name).is_empty() {
            self.error = Some("Name is required.".into());
            return Vec::new();
        }
        if js::trim(&self.root_path).is_empty() {
            self.error = Some("Root folder is required.".into());
            return Vec::new();
        }
        let next_root = js::trim(&self.root_path).to_owned();
        let root_changed = next_root != active.info.root_path;
        self.saving = true;
        self.error = None;
        let id = active.id().to_owned();
        let patch = self.patch(&active);
        let removed = self.removed_kinds(&active);
        self.save = Some(SaveRun {
            active,
            next_root: next_root.clone(),
            root_changed,
            move_sessions,
            move_warning: None,
            patch,
            removed,
        });
        if root_changed && move_sessions.is_none() {
            return vec![Out::Preview { id }];
        }
        self.after_preview()
    }

    /// The move-sessions preview answered (page.tsx:189-201): ask, or save
    /// straight on when the old root has no sessions.
    pub fn preview_settled(&mut self, preview: Option<PreviewCounts>) -> Vec<Out> {
        let Some(run) = &self.save else {
            return Vec::new();
        };
        if let Some(prompt) = prompt_for(preview, &run.active.info.root_path, &run.next_root) {
            self.move_prompt = Some(prompt);
            self.finish_run();
            return Vec::new();
        }
        self.after_preview()
    }

    /// Past the preview: the move (when asked to), else the update.
    fn after_preview(&mut self) -> Vec<Out> {
        let Some(run) = &self.save else {
            return Vec::new();
        };
        if run.root_changed && run.move_sessions == Some(true) {
            return vec![Out::Move {
                id: run.active.id().to_owned(),
                to: run.next_root.clone(),
            }];
        }
        self.update()
    }

    /// The move answered (page.tsx:211-228): an error ends the save, a
    /// partial move leaves a warning for after it.
    pub fn move_settled(&mut self, reply: MoveReply) -> Vec<Out> {
        let MoveReply::Answered { ok, status, body } = reply else {
            // `await fetch` rejected: onSave throws, `finally` resets.
            self.finish_run();
            return Vec::new();
        };
        match move_result(ok, status, &body) {
            Err(e) => {
                self.error = Some(e);
                self.finish_run();
                Vec::new()
            }
            Ok(warning) => {
                if let Some(run) = &mut self.save {
                    run.move_warning = warning;
                }
                self.update()
            }
        }
    }

    fn update(&mut self) -> Vec<Out> {
        let Some(run) = &self.save else {
            return Vec::new();
        };
        vec![Out::Update {
            id: run.active.id().to_owned(),
            patch: run.patch.clone(),
        }]
    }

    /// `update()` answered (page.tsx:277-296): "Save failed.", or the
    /// list re-read and the removed kinds' backlog marked read.
    pub fn update_settled(&mut self, ok: bool) -> Vec<Out> {
        let Some(run) = &self.save else {
            return Vec::new();
        };
        if !ok {
            self.error = Some("Save failed.".into());
            self.finish_run();
            return Vec::new();
        }
        let mut out = vec![Out::Refresh];
        if run.removed.is_empty() {
            out.extend(self.reads_settled());
        } else {
            out.push(Out::ReadByKind {
                workspace_id: run.active.id().to_owned(),
                kinds: run.removed.clone(),
            });
        }
        out
    }

    /// The mark-read calls finished (each best effort): the image, then
    /// done (page.tsx:297-307).
    pub fn reads_settled(&mut self) -> Vec<Out> {
        let Some(run) = &self.save else {
            return Vec::new();
        };
        if let Some(img) = &self.icon.pending {
            return vec![Out::UploadIcon {
                id: run.active.id().to_owned(),
                bytes: img.bytes.clone(),
            }];
        }
        self.saved();
        Vec::new()
    }

    /// `uploadIcon` answered (page.tsx:298-304).
    pub fn upload_settled(&mut self, ok: bool) -> Vec<Out> {
        if self.save.is_none() {
            return Vec::new();
        }
        if !ok {
            self.error = Some("Saved, but icon upload failed.".into());
            self.finish_run();
            return Vec::new();
        }
        self.icon.pending = None;
        self.saved();
        // `uploadIcon`'s own `update` re-reads the list.
        vec![Out::Refresh]
    }

    /// The end of a save that landed (page.tsx:306-307).
    fn saved(&mut self) {
        self.saved_tick += 1;
        if let Some(w) = self.save.as_ref().and_then(|r| r.move_warning.clone()) {
            self.error = Some(w);
        }
        self.finish_run();
    }

    /// `finally { setSaving(false) }`.
    fn finish_run(&mut self) {
        self.saving = false;
        self.save = None;
    }

    /// The prompt's answers (page.tsx:921-929).
    pub fn move_cancel(&mut self) {
        self.move_prompt = None;
    }

    pub fn move_keep(&mut self) -> Vec<Out> {
        self.move_prompt = None;
        self.save(Some(false))
    }

    pub fn move_confirm(&mut self) -> Vec<Out> {
        self.move_prompt = None;
        self.save(Some(true))
    }

    /// The PATCH body (page.tsx:230-266): the stored defaults carried
    /// forward with the model and mode set or deleted in place and the
    /// notifications replaced; the commit prefix; the icon when it's a
    /// letter, or the stored image when no new one was picked.
    pub fn patch(&self, active: &ActiveWorkspace) -> Value {
        let mut defaults = active.info.defaults.clone().unwrap_or_default();
        let model = js::trim(&self.model);
        if model.is_empty() {
            defaults.shift_remove("model");
        } else {
            defaults.insert("model".into(), model.into());
        }
        if self.mode.is_empty() {
            defaults.shift_remove("permissionMode");
        } else {
            defaults.insert("permissionMode".into(), self.mode.clone().into());
        }
        let mut np = Map::new();
        np.insert("enabled".into(), self.notify_enabled.into());
        np.insert("onClick".into(), self.notify_on_click.clone().into());
        np.insert("enabledKinds".into(), self.notify_kinds.clone().into());
        np.insert("showPreviews".into(), self.notify_show_previews.into());
        defaults.insert("notifications".into(), Value::Object(np));
        let mut cp = Map::new();
        cp.insert("enabled".into(), self.prefix_enabled.into());
        cp.insert(
            "branchPattern".into(),
            js::trim(&self.branch_pattern).into(),
        );
        cp.insert("template".into(), self.template.clone().into());
        let icon = match self.icon.kind {
            IconKind::Letter => Some(Icon::Letter {
                letter: self.icon.letter.clone(),
                color: self.icon.color.clone(),
            }),
            IconKind::Image if self.icon.pending.is_some() => None,
            IconKind::Image => active
                .info
                .icon
                .is_image()
                .then(|| active.info.icon.clone()),
        };
        let mut patch = Map::new();
        patch.insert("name".into(), js::trim(&self.name).into());
        patch.insert("rootPath".into(), js::trim(&self.root_path).into());
        patch.insert("defaults".into(), Value::Object(defaults));
        patch.insert("commitPrefix".into(), Value::Object(cp));
        if let Some(icon) = icon {
            patch.insert("icon".into(), icon.to_json());
        }
        Value::Object(patch)
    }

    /// The kinds the save turns off, against the stored set (page.tsx:270).
    pub fn removed_kinds(&self, active: &ActiveWorkspace) -> Vec<String> {
        let prev = active.enabled_kinds().unwrap_or_else(|| {
            DEFAULT_ENABLED_KINDS
                .iter()
                .map(|k| (*k).to_owned())
                .collect()
        });
        let mut out: Vec<String> = Vec::new();
        for k in prev {
            if !self.notify_kinds.contains(&k) && !out.contains(&k) {
                out.push(k);
            }
        }
        out
    }

    // ---- delete -----------------------------------------------------------

    /// Delete workspace: the `confirm()` (page.tsx:313).
    pub fn delete(&mut self) {
        if self.active.is_some() {
            self.confirm_delete = true;
        }
    }

    /// The `confirm()` text.
    pub fn delete_confirm_text(&self) -> String {
        let name = self
            .active
            .as_ref()
            .map(|a| a.info.name.as_str())
            .unwrap_or_default();
        format!("Delete workspace \"{name}\"? Sessions and files on disk are unaffected.")
    }

    /// The `confirm()` answered.
    pub fn delete_answered(&mut self, yes: bool) -> Vec<Out> {
        self.confirm_delete = false;
        match (&self.active, yes) {
            (Some(a), true) => vec![Out::Remove {
                id: a.id().to_owned(),
            }],
            _ => Vec::new(),
        }
    }

    /// `remove()` answered (page.tsx:322-331).
    pub fn remove_settled(&mut self, ok: bool) -> Vec<Out> {
        if !ok {
            self.error = Some("Delete failed.".into());
            return Vec::new();
        }
        vec![Out::Deleted]
    }
}

/// `POST /api/workspaces/<id>/move-sessions`' answer.
#[derive(Clone, Debug, PartialEq)]
pub enum MoveReply {
    /// `res.ok`, `res.status` and `await res.json().catch(() => ({}))`.
    Answered { ok: bool, status: u16, body: Value },
    /// The fetch rejected.
    Rejected,
}
