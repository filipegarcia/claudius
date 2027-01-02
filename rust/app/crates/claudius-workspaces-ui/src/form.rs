//! `WorkspaceForm` (components/workspaces/WorkspaceForm.tsx) as a model:
//! the name and root, the icon ([`IconPicker`]), the defaults for new
//! sessions, the submit and its two phases (save, then the image upload),
//! and `createdRef`. Every rule cites its TS line. The view is
//! [`crate::view::form::WorkspaceForm`].

use claudius_agent::js;
use claudius_core::caps;
use claudius_core::js_string;
use serde_json::{Map, Value};

use crate::types::{Icon, PRESET_COLORS, WorkspaceInfo, derived_letter, upper, utf16_prefix};

/// The icon's kind toggle (`iconKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconKind {
    Letter,
    Image,
}

/// An image picked for upload (`PendingImage`: the file, here its bytes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingImage {
    pub bytes: Vec<u8>,
    pub name: String,
}

/// The icon section (WorkspaceForm.tsx:350-477), shared with the
/// Workspace settings page (U25): the Letter / Image toggle, the letter
/// and its color swatch, the picked image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconPicker {
    pub kind: IconKind,
    pub letter: String,
    pub color: String,
    pub pending: Option<PendingImage>,
    /// The workspace already has an uploaded image (the preview shows
    /// `/api/workspaces/<id>/icon` until another is picked).
    pub has_current_image: bool,
}

impl IconPicker {
    /// The state for a workspace (`None`: a new one) (WorkspaceForm.tsx:64-71).
    pub fn new(initial: Option<&WorkspaceInfo>) -> IconPicker {
        let (kind, letter, color) = match initial.map(|w| (&w.icon, w)) {
            Some((Icon::Letter { letter, color }, _)) => {
                (IconKind::Letter, letter.clone(), color.clone())
            }
            // `(initial?.name ?? "C").charAt(0).toUpperCase()`.
            Some((Icon::Image { .. } | Icon::Other(_), w)) => (
                IconKind::Image,
                w.name.chars().next().map(upper).unwrap_or_default(),
                PRESET_COLORS[0].to_owned(),
            ),
            None => (IconKind::Letter, "C".into(), PRESET_COLORS[0].to_owned()),
        };
        IconPicker {
            kind,
            letter,
            color,
            pending: None,
            has_current_image: initial.is_some_and(|w| w.icon.is_image()),
        }
    }

    /// The letter field: `e.target.value.slice(0, 2)` (WorkspaceForm.tsx:387).
    pub fn set_letter(&mut self, text: &str) {
        self.letter = utf16_prefix(text, 2);
    }

    /// `pickImageFile`: the image becomes the pending one and the kind
    /// flips to Image (WorkspaceForm.tsx:219).
    pub fn pick_image(&mut self, image: PendingImage) {
        self.pending = Some(image);
        self.kind = IconKind::Image;
    }

    /// The preview's ✕ (WorkspaceForm.tsx:432).
    pub fn remove_pending(&mut self) {
        self.pending = None;
    }

    /// The letter swatch's text: `letter || "?"`, and `?` for half an emoji,
    /// which can't be drawn.
    pub fn swatch_text(&self) -> &str {
        if self.letter.is_empty()
            || self
                .letter
                .chars()
                .any(|c| js_string::lone_unit(c).is_some())
        {
            "?"
        } else {
            &self.letter
        }
    }

    /// The icon a save sends: the letter icon, or `undefined` for an image
    /// (saved with its placeholder, then uploaded) (WorkspaceForm.tsx:234).
    pub fn submitted_icon(&self) -> Option<Icon> {
        match self.kind {
            IconKind::Letter => Some(Icon::Letter {
                letter: self.letter.clone(),
                color: self.color.clone(),
            }),
            IconKind::Image => None,
        }
    }
}

/// The permission modes the select offers, after `(auto — Claudius
/// default)` (WorkspaceForm.tsx:524-528).
pub const PERMISSION_MODES: [&str; 4] = ["default", "acceptEdits", "plan", "bypassPermissions"];

/// The empty mode's option text.
pub const MODE_UNSET_LABEL: &str = "(auto \u{2014} Claudius default)";

/// The checkboxes of the Advanced block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Sandbox,
    SandboxNoFs,
    SandboxLogins,
    SandboxNewRepos,
    SandboxStrict,
    SandboxStayIn,
    OneM,
    Ephemeral,
    Restricted,
}

/// The text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Name,
    RootPath,
    Letter,
    Budget,
    Fallback,
    TaskBudget,
    MaxTurns,
    SandboxDomains,
    SysAppend,
    PlanInstr,
    AddlDirs,
}

/// `onSubmit`'s input (`create`'s body): `{name, rootPath, icon?, defaults}`.
#[derive(Clone, Debug, PartialEq)]
pub struct SubmitInput {
    pub name: String,
    pub root_path: String,
    pub icon: Option<Icon>,
    pub defaults: Map<String, Value>,
}

impl SubmitInput {
    /// `JSON.stringify(input)` (`icon` dropped when undefined).
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("name".into(), self.name.clone().into());
        m.insert("rootPath".into(), self.root_path.clone().into());
        if let Some(icon) = &self.icon {
            m.insert("icon".into(), icon.to_json());
        }
        m.insert("defaults".into(), Value::Object(self.defaults.clone()));
        Value::Object(m)
    }
}

/// A request's answer, as the caller reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply<T> {
    Ok(T),
    /// Not ok: the message the form shows.
    Failed(String),
    /// The fetch rejected (the TS doesn't catch it: no message shows).
    Rejected(String),
}

/// What the form asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/agents?cwd=` for the Agent select; the answer goes to
    /// [`FormModel::agents_loaded`] with the generation.
    LoadAgents { generation: u64, cwd: String },
    /// `onSubmit(input)`: `POST /api/workspaces` (new) or the caller's
    /// `PATCH` (edit), then [`FormModel::submit_settled`].
    Submit(SubmitInput),
    /// `onIconUpload(id, file)`, then [`FormModel::upload_settled`].
    UploadIcon { id: String, bytes: Vec<u8> },
    /// `onCreated(workspace)`: the new workspace exists (and its image is
    /// up); the host navigates into it.
    Created(Value),
    /// An edit saved (the caller closes the form).
    Saved(Value),
    /// `onCancel`.
    Cancel,
}

/// The form (see the module docs). Fields are the TS state's.
#[derive(Clone, Debug, PartialEq)]
pub struct FormModel {
    pub initial: Option<WorkspaceInfo>,
    pub name: String,
    pub root_path: String,
    pub icon: IconPicker,
    pub default_model: String,
    /// `""` or one of [`PERMISSION_MODES`].
    pub default_mode: String,
    pub default_agent: String,
    pub default_budget: String,
    pub default_task_budget: String,
    pub default_max_turns: String,
    pub default_fallback: String,
    pub sandbox: bool,
    pub sandbox_no_fs: bool,
    pub sandbox_logins: bool,
    pub sandbox_new_repos: bool,
    pub sandbox_domains: String,
    pub sandbox_strict: bool,
    /// No command leaves the sandbox (`sandboxDisallowUnsandboxedCommands`).
    pub sandbox_stay_in: bool,
    pub one_m: bool,
    pub ephemeral: bool,
    pub restricted: bool,
    pub sys_append: String,
    pub plan_instr: String,
    pub addl_dirs: String,
    pub agent_names: Vec<String>,
    pub show_advanced: bool,
    pub submitting: bool,
    pub error: Option<String>,
    pub show_picker: bool,
    pub show_model_picker: bool,
    /// `createdRef`: the workspace a first save made.
    pub created: Option<Value>,
    /// The last save's answer (an edit's, for [`Out::Saved`]).
    last_saved: Option<Value>,
    last_name: String,
    agents_generation: u64,
    agents_cwd: String,
}

fn str_field(d: Option<&Map<String, Value>>, k: &str) -> String {
    d.and_then(|d| d.get(k))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// `x != null ? String(x) : ""`.
fn num_field(d: Option<&Map<String, Value>>, k: &str) -> String {
    match d.and_then(|d| d.get(k)) {
        None | Some(Value::Null) => String::new(),
        v => js::to_string(v),
    }
}

fn lines_field(d: Option<&Map<String, Value>>, k: &str) -> String {
    d.and_then(|d| d.get(k))
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|v| js::to_string(Some(v))).collect::<Vec<_>>())
        .unwrap_or_default()
        .join("\n")
}

/// `hasAdvancedSaved` (WorkspaceForm.tsx:152): any advanced default set.
pub fn has_advanced_saved(d: Option<&Map<String, Value>>) -> bool {
    let Some(d) = d else {
        return false;
    };
    let t = |k: &str| d.get(k).is_some_and(js::truthy);
    t("maxBudgetUsd")
        || t("fallbackModel")
        || t("taskBudgetTokens")
        || t("maxTurns")
        || t("sandboxEnabled")
        || t("sandboxFilesystemDisabled")
        || t("enable1mContext")
        || d.get("persistSession") == Some(&Value::Bool(false))
        || t("restrictedMode")
        || t("systemPromptAppend")
        || t("planModeInstructions")
        || d.get("additionalDirectories")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
}

/// The non-empty trimmed lines (`split("\n").map(trim).filter(Boolean)`).
pub fn trimmed_lines(text: &str) -> Vec<String> {
    text.split('\n')
        .map(js::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

fn num(n: f64) -> Value {
    if n.fract() == 0. && n.abs() < 9.007_199_254_740_992e15 {
        Value::from(n as i64)
    } else {
        serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)
    }
}

impl FormModel {
    /// The form over `initial` (`None`: a new workspace), and its first
    /// agents read (the effect runs on mount).
    pub fn new(initial: Option<WorkspaceInfo>) -> (FormModel, Vec<Out>) {
        let d = initial.as_ref().and_then(|w| w.defaults.as_ref());
        let name = initial.as_ref().map(|w| w.name.clone()).unwrap_or_default();
        let mut m = FormModel {
            icon: IconPicker::new(initial.as_ref()),
            root_path: initial
                .as_ref()
                .map(|w| w.root_path.clone())
                .unwrap_or_default(),
            default_model: str_field(d, "model"),
            // New workspaces start on bypassPermissions; an edit keeps
            // what was saved, "" included (WorkspaceForm.tsx:73-78).
            default_mode: if initial.is_some() {
                str_field(d, "permissionMode")
            } else {
                "bypassPermissions".into()
            },
            default_agent: str_field(d, "agent"),
            default_budget: num_field(d, "maxBudgetUsd"),
            default_task_budget: num_field(d, "taskBudgetTokens"),
            default_max_turns: num_field(d, "maxTurns"),
            default_fallback: str_field(d, "fallbackModel"),
            sandbox: d.and_then(|d| d.get("sandboxEnabled")) == Some(&Value::Bool(true)),
            sandbox_no_fs: d.and_then(|d| d.get("sandboxFilesystemDisabled"))
                == Some(&Value::Bool(true)),
            sandbox_logins: d.and_then(|d| d.get("sandboxAllowSavedLogins"))
                == Some(&Value::Bool(true)),
            sandbox_new_repos: d.and_then(|d| d.get("sandboxAllowNewRepositories"))
                == Some(&Value::Bool(true)),
            sandbox_domains: lines_field(d, "sandboxNetworkAllowedDomains"),
            sandbox_stay_in: d.and_then(|d| d.get("sandboxDisallowUnsandboxedCommands"))
                == Some(&Value::Bool(true)),
            sandbox_strict: d.and_then(|d| d.get("sandboxNetworkStrictAllowlist"))
                == Some(&Value::Bool(true)),
            one_m: d.and_then(|d| d.get("enable1mContext")) == Some(&Value::Bool(true)),
            ephemeral: d.and_then(|d| d.get("persistSession")) == Some(&Value::Bool(false)),
            restricted: d.and_then(|d| d.get("restrictedMode")) == Some(&Value::Bool(true)),
            sys_append: str_field(d, "systemPromptAppend"),
            plan_instr: str_field(d, "planModeInstructions"),
            addl_dirs: lines_field(d, "additionalDirectories"),
            agent_names: Vec::new(),
            show_advanced: has_advanced_saved(d),
            submitting: false,
            error: None,
            show_picker: false,
            show_model_picker: false,
            created: None,
            last_saved: None,
            last_name: name.clone(),
            agents_generation: 0,
            agents_cwd: String::new(),
            name,
            initial,
        };
        let outs = m.agents_effect();
        (m, outs)
    }

    /// The header's title (WorkspaceForm.tsx:318).
    pub fn title(&self) -> String {
        match &self.initial {
            Some(w) => format!("Edit {}", w.name),
            None => "New workspace".into(),
        }
    }

    pub fn is_edit(&self) -> bool {
        self.initial.is_some()
    }

    /// The agents effect (WorkspaceForm.tsx:197): re-runs when `rootPath`
    /// changes; an empty one reads nothing (and keeps the last list).
    fn agents_effect(&mut self) -> Vec<Out> {
        if self.agents_cwd == self.root_path && self.agents_generation > 0 {
            return Vec::new();
        }
        self.agents_cwd = self.root_path.clone();
        // A new run cancels the last one's answer.
        self.agents_generation += 1;
        let cwd = js::trim(&self.root_path);
        if cwd.is_empty() {
            return Vec::new();
        }
        vec![Out::LoadAgents {
            generation: self.agents_generation,
            cwd: cwd.to_owned(),
        }]
    }

    /// `GET /api/agents` answered: the scopes' file names, deduped and
    /// sorted (`localeCompare`); `None` (not ok / failed) keeps the list.
    pub fn agents_loaded(&mut self, generation: u64, names: Option<Vec<String>>) {
        if generation != self.agents_generation {
            return;
        }
        if let Some(names) = names {
            let mut uniq: Vec<String> = Vec::new();
            for n in names {
                if !uniq.contains(&n) {
                    uniq.push(n);
                }
            }
            uniq.sort_by(|a, b| claudius_core::collate::locale_compare(a, b));
            self.agent_names = uniq;
        }
    }

    /// Types into a text field.
    pub fn set_field(&mut self, field: Field, text: &str) -> Vec<Out> {
        let t = text.to_owned();
        match field {
            Field::Name => {
                self.name = t;
                // The letter follows the name for a new workspace
                // (WorkspaceForm.tsx:181-185).
                if self.last_name != self.name {
                    self.last_name = self.name.clone();
                    if self.initial.is_none() {
                        self.icon.letter = derived_letter(&self.name, "C");
                    }
                }
            }
            Field::RootPath => {
                self.root_path = t;
                return self.agents_effect();
            }
            Field::Letter => self.icon.set_letter(text),
            Field::Budget => self.default_budget = t,
            Field::Fallback => self.default_fallback = t,
            Field::TaskBudget => self.default_task_budget = t,
            Field::MaxTurns => self.default_max_turns = t,
            Field::SandboxDomains => self.sandbox_domains = t,
            Field::SysAppend => self.sys_append = t,
            Field::PlanInstr => self.plan_instr = t,
            Field::AddlDirs => self.addl_dirs = t,
        }
        Vec::new()
    }

    /// A field's current text.
    pub fn field(&self, field: Field) -> &str {
        match field {
            Field::Name => &self.name,
            Field::RootPath => &self.root_path,
            Field::Letter => &self.icon.letter,
            Field::Budget => &self.default_budget,
            Field::Fallback => &self.default_fallback,
            Field::TaskBudget => &self.default_task_budget,
            Field::MaxTurns => &self.default_max_turns,
            Field::SandboxDomains => &self.sandbox_domains,
            Field::SysAppend => &self.sys_append,
            Field::PlanInstr => &self.plan_instr,
            Field::AddlDirs => &self.addl_dirs,
        }
    }

    /// A checkbox. Turning the sandbox off clears its nested options
    /// (WorkspaceForm.tsx:642-647).
    pub fn set_toggle(&mut self, t: Toggle, on: bool) {
        match t {
            Toggle::Sandbox => {
                self.sandbox = on;
                if !on {
                    self.sandbox_no_fs = false;
                    self.sandbox_logins = false;
                    self.sandbox_new_repos = false;
                    self.sandbox_strict = false;
                    self.sandbox_stay_in = false;
                }
            }
            Toggle::SandboxNoFs => self.sandbox_no_fs = on,
            Toggle::SandboxLogins => {
                if !self.sandbox_no_fs {
                    self.sandbox_logins = on;
                }
            }
            Toggle::SandboxNewRepos => self.sandbox_new_repos = on,
            Toggle::SandboxStrict => self.sandbox_strict = on,
            Toggle::SandboxStayIn => self.sandbox_stay_in = on,
            Toggle::OneM => self.one_m = on,
            Toggle::Ephemeral => self.ephemeral = on,
            Toggle::Restricted => self.restricted = on,
        }
    }

    pub fn toggle(&self, t: Toggle) -> bool {
        match t {
            Toggle::Sandbox => self.sandbox,
            Toggle::SandboxNoFs => self.sandbox_no_fs,
            // Without filesystem isolation saved logins are readable anyway
            // (WorkspaceForm.tsx:678).
            Toggle::SandboxLogins => self.sandbox_logins && !self.sandbox_no_fs,
            Toggle::SandboxNewRepos => self.sandbox_new_repos,
            Toggle::SandboxStrict => self.sandbox_strict,
            Toggle::SandboxStayIn => self.sandbox_stay_in,
            Toggle::OneM => self.one_m,
            Toggle::Ephemeral => self.ephemeral,
            Toggle::Restricted => self.restricted,
        }
    }

    /// The Agent select's options after `(default agent)`: a saved agent
    /// not in the list first, then the list (WorkspaceForm.tsx:541-548).
    pub fn agent_options(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.default_agent.is_empty() && !self.agent_names.contains(&self.default_agent) {
            out.push(self.default_agent.clone());
        }
        out.extend(self.agent_names.iter().cloned());
        out
    }

    /// The model button's text (WorkspaceForm.tsx:504).
    pub fn model_label(&self) -> &str {
        if self.default_model.is_empty() {
            "(inherit machine default)"
        } else {
            &self.default_model
        }
    }

    /// The model picker's choice: `""` is "Inherit" (WorkspaceForm.tsx:811).
    pub fn pick_model(&mut self, value: &str) {
        self.default_model = value.to_owned();
        self.show_model_picker = false;
    }

    /// The directory picker's pick (WorkspaceForm.tsx:798).
    pub fn pick_root(&mut self, path: &str) -> Vec<Out> {
        self.show_picker = false;
        self.set_field(Field::RootPath, path)
    }

    /// Save's `disabled` (WorkspaceForm.tsx:787).
    pub fn save_disabled(&self) -> bool {
        self.submitting || js::trim(&self.name).is_empty() || js::trim(&self.root_path).is_empty()
    }

    /// Save's label.
    pub fn save_label(&self) -> &'static str {
        if self.submitting {
            "Saving\u{2026}"
        } else {
            "Save"
        }
    }

    /// A cap field for the save: its amount, or what is stored where that
    /// can't be read and the field still shows it.
    fn cap(&self, key: &str, text: &str, counts: bool) -> Option<Value> {
        match caps::parse(text, counts) {
            Ok(n) => n.map(num),
            Err(_) => self.stored_cap(key, text),
        }
    }

    /// The stored value of a cap field that wasn't changed.
    fn stored_cap(&self, key: &str, text: &str) -> Option<Value> {
        let d = self.initial.as_ref()?.defaults.as_ref();
        let stored = d.and_then(|d| d.get(key)).cloned();
        stored.filter(|_| num_field(d, key) == text)
    }

    /// Why a cap field that was changed can't be saved.
    fn cap_error(&self) -> Option<String> {
        caps::WORKSPACE_CAPS
            .into_iter()
            .find_map(|(key, label, counts)| {
                let text = match key {
                    "maxBudgetUsd" => &self.default_budget,
                    "taskBudgetTokens" => &self.default_task_budget,
                    _ => &self.default_max_turns,
                };
                let why = caps::parse(text, counts).err()?;
                let kept = self.stored_cap(key, text).is_some();
                (!kept).then(|| format!("{label} {why}"))
            })
    }

    /// The defaults a save sends (WorkspaceForm.tsx:235-288): the saved
    /// ones carried forward, each field set or deleted in place.
    pub fn build_defaults(&self) -> Map<String, Value> {
        let mut d = self
            .initial
            .as_ref()
            .and_then(|w| w.defaults.clone())
            .unwrap_or_default();
        fn set(d: &mut Map<String, Value>, k: &str, v: Option<Value>) {
            match v {
                Some(v) => {
                    d.insert(k.into(), v);
                }
                None => {
                    d.shift_remove(k);
                }
            }
        }
        let text = |s: &str| {
            let t = js::trim(s);
            (!t.is_empty()).then(|| Value::from(t))
        };
        set(&mut d, "model", text(&self.default_model));
        set(
            &mut d,
            "permissionMode",
            (!self.default_mode.is_empty()).then(|| Value::from(self.default_mode.clone())),
        );
        set(&mut d, "agent", text(&self.default_agent));
        set(
            &mut d,
            "maxBudgetUsd",
            self.cap("maxBudgetUsd", &self.default_budget, false),
        );
        set(
            &mut d,
            "taskBudgetTokens",
            self.cap("taskBudgetTokens", &self.default_task_budget, true),
        );
        set(
            &mut d,
            "maxTurns",
            self.cap("maxTurns", &self.default_max_turns, true),
        );
        set(&mut d, "fallbackModel", text(&self.default_fallback));
        set(
            &mut d,
            "sandboxEnabled",
            self.sandbox.then_some(Value::Bool(true)),
        );
        set(
            &mut d,
            "sandboxFilesystemDisabled",
            (self.sandbox && self.sandbox_no_fs).then_some(Value::Bool(true)),
        );
        // Without filesystem isolation saved logins are readable anyway (CC 2.1.341).
        set(
            &mut d,
            "sandboxAllowSavedLogins",
            (self.sandbox && !self.sandbox_no_fs && self.sandbox_logins)
                .then_some(Value::Bool(true)),
        );
        // SDK 0.3.346 — macOS: let sandboxed commands git clone / git init in cwd.
        set(
            &mut d,
            "sandboxAllowNewRepositories",
            (self.sandbox && self.sandbox_new_repos).then_some(Value::Bool(true)),
        );
        let domains = trimmed_lines(&self.sandbox_domains);
        set(
            &mut d,
            "sandboxNetworkAllowedDomains",
            (self.sandbox && !domains.is_empty()).then(|| Value::from(domains)),
        );
        set(
            &mut d,
            "sandboxNetworkStrictAllowlist",
            (self.sandbox && self.sandbox_strict).then_some(Value::Bool(true)),
        );
        set(
            &mut d,
            "sandboxDisallowUnsandboxedCommands",
            (self.sandbox && self.sandbox_stay_in).then_some(Value::Bool(true)),
        );
        set(
            &mut d,
            "enable1mContext",
            self.one_m.then_some(Value::Bool(true)),
        );
        set(
            &mut d,
            "persistSession",
            self.ephemeral.then_some(Value::Bool(false)),
        );
        set(
            &mut d,
            "restrictedMode",
            self.restricted.then_some(Value::Bool(true)),
        );
        set(&mut d, "systemPromptAppend", text(&self.sys_append));
        set(&mut d, "planModeInstructions", text(&self.plan_instr));
        let dirs = trimmed_lines(&self.addl_dirs);
        set(
            &mut d,
            "additionalDirectories",
            (!dirs.is_empty()).then(|| Value::from(dirs)),
        );
        d
    }

    /// Save (WorkspaceForm.tsx:225): the required fields, then the save, or
    /// straight to the upload when an earlier save already created it.
    pub fn submit(&mut self) -> Vec<Out> {
        self.error = None;
        if js::trim(&self.name).is_empty() {
            self.error = Some("name required".into());
            return Vec::new();
        }
        if js::trim(&self.root_path).is_empty() {
            self.error = Some("rootPath required".into());
            return Vec::new();
        }
        if let Some(why) = self.cap_error() {
            self.error = Some(why);
            return Vec::new();
        }
        self.submitting = true;
        if let Some(ws) = self.created.clone() {
            return self.saved(ws);
        }
        vec![Out::Submit(SubmitInput {
            name: js::trim(&self.name).to_owned(),
            root_path: js::trim(&self.root_path).to_owned(),
            icon: self.icon.submitted_icon(),
            defaults: self.build_defaults(),
        })]
    }

    /// `onSubmit` answered.
    pub fn submit_settled(&mut self, reply: Reply<Value>) -> Vec<Out> {
        match reply {
            Reply::Ok(ws) => self.saved(ws),
            Reply::Failed(e) => {
                self.error = Some(e);
                self.submitting = false;
                Vec::new()
            }
            Reply::Rejected(_) => {
                self.submitting = false;
                Vec::new()
            }
        }
    }

    /// After a save: remember a new workspace, upload a pending image,
    /// else hand off (WorkspaceForm.tsx:301-309).
    fn saved(&mut self, ws: Value) -> Vec<Out> {
        self.last_saved = Some(ws.clone());
        if self.initial.is_none() {
            self.created = Some(ws.clone());
        }
        if let Some(img) = &self.icon.pending {
            let id = ws
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            return vec![Out::UploadIcon {
                id,
                bytes: img.bytes.clone(),
            }];
        }
        self.submitting = false;
        self.finished(ws)
    }

    fn finished(&self, ws: Value) -> Vec<Out> {
        if self.initial.is_none() {
            vec![Out::Created(ws)]
        } else {
            vec![Out::Saved(ws)]
        }
    }

    /// The image upload answered (WorkspaceForm.tsx:302-309).
    pub fn upload_settled(&mut self, ok: bool) -> Vec<Out> {
        self.submitting = false;
        if !ok {
            self.error = Some("workspace saved, but icon upload failed".into());
            return Vec::new();
        }
        let ws = self.last_saved.clone().unwrap_or(Value::Null);
        self.finished(ws)
    }

    /// The ✕, Escape, the backdrop and Cancel (`close`,
    /// WorkspaceForm.tsx:57): a workspace created already still hands off,
    /// but not while its image uploads: that hands off when it is there.
    pub fn close(&self) -> Out {
        match &self.created {
            Some(_) if self.submitting => Out::Cancel,
            Some(ws) => Out::Created(ws.clone()),
            None => Out::Cancel,
        }
    }

    /// The Delete button's `confirm()` text (edit only).
    pub fn delete_confirm_text(&self) -> Option<String> {
        self.initial.as_ref().map(|w| {
            format!(
                "Delete workspace \"{}\"? Sessions and files on disk are unaffected.",
                w.name
            )
        })
    }
}

/// `GET /api/agents?cwd=`'s names (WorkspaceForm.tsx:203-210): every
/// scope's files' string `name`s.
pub fn agent_names_from_json(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for s in v
        .get("scopes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for f in s
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(n) = f.get("name").and_then(Value::as_str) {
                out.push(n.to_owned());
            }
        }
    }
    out
}
