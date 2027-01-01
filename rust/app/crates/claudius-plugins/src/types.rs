//! The JSON the Plugins page reads, its labels and its pure rules:
//! `app/plugins/page.tsx` with `lib/client/usePlugins.ts`, and the shared
//! helpers it imports (`enabled-plugin-value.ts`, `plugin-ref-lint.ts`'s
//! `lintPluginRef`, `plugin-trust.ts`, `parse-init.ts`'s
//! `describeManagedLock`).

use std::collections::{BTreeMap, BTreeSet};

use claudius_agent::js;
use claudius_core::plugins::{PluginLoadError, PluginManagedLock};
use serde_json::{Map, Value};

/// `SettingsScope`: the settings file a toggle writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    User,
    Project,
    Local,
}

impl Scope {
    /// The tabs' order (page.tsx:162).
    pub const ALL: [Scope; 3] = [Scope::User, Scope::Project, Scope::Local];

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::User => "user",
            Scope::Project => "project",
            Scope::Local => "local",
        }
    }

    /// `SCOPE_LABELS` (page.tsx:49).
    pub fn label(self) -> &'static str {
        match self {
            Scope::User => "User",
            Scope::Project => "Project",
            Scope::Local => "Local",
        }
    }

    pub fn parse(s: &str) -> Option<Scope> {
        match s {
            "user" => Some(Scope::User),
            "project" => Some(Scope::Project),
            "local" => Some(Scope::Local),
            _ => None,
        }
    }

    /// `PRECEDENCE` (enabled-plugin-value.ts:33): later scopes override
    /// earlier ones.
    pub fn precedence(self) -> u8 {
        match self {
            Scope::User => 0,
            Scope::Project => 1,
            Scope::Local => 2,
        }
    }
}

// ---- the engine's words -------------------------------------------------------

/// `PLUGIN_RUNS_CODE_NOTE` (plugin-trust.ts:16).
pub const PLUGIN_RUNS_CODE_NOTE: &str =
    "Plugins can run code on your computer, with access to your files and shell.";

/// `PLUGIN_INSTALL_TRUST_WARNING` (plugin-trust.ts:19).
pub const PLUGIN_INSTALL_TRUST_WARNING: &str = "Plugins can run code on your computer, with access to your files and shell. Make sure you trust a plugin before installing, updating, or using it. Anthropic does not control what MCP servers, files, or other software are included in plugins and cannot verify that they will work as intended or that they won't change. See each plugin's homepage for more information.";

/// `MARKETPLACE_TRUST_NOTE` (plugin-trust.ts:26).
pub const MARKETPLACE_TRUST_NOTE: &str = "Plugins from this marketplace can run code on your computer, with access to your files and shell. Only add marketplaces you trust.";

/// `VERSION_LIST_NOT_ENABLED_MESSAGE` (enabled-plugin-value.ts:27).
pub const VERSION_LIST_NOT_ENABLED_MESSAGE: &str = "Not enabled because its enabledPlugins entry is a version list. Only the value true turns on a marketplace plugin.";

/// The install form's placeholder (page.tsx:362).
pub const INSTALL_PLACEHOLDER: &str = "frontend-design@claude-plugins-official";
/// The marketplace-source field's placeholder (page.tsx:369).
pub const SOURCE_PLACEHOLDER: &str = "marketplace source (optional) \u{2014} e.g. owner/repo";
/// The catalog search's placeholder (page.tsx:522).
pub const SEARCH_PLACEHOLDER: &str = "Search by name, description, marketplace\u{2026}";

/// `install`'s answer without a live session (usePlugins.ts:211).
pub const NO_SESSION_ERROR: &str = "no live session \u{2014} open the chat first";

/// CC 2.1.268 (G7): the delays after a sent install at which the list
/// re-reads itself (`INSTALL_REFRESH_DELAYS_MS`, usePlugins.ts:14).
pub const INSTALL_REFRESH_DELAYS_MS: [u64; 3] = [2000, 5000, 10000];

// ---- the JSON -------------------------------------------------------------------

/// `PluginsByScope` (lib/server/plugins.ts:30): one scope's settings.
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeView {
    pub scope: Scope,
    pub path: String,
    /// The raw `enabledPlugins` values, in the file's key order.
    pub enabled_plugins: Map<String, Value>,
    /// The redacted marketplace views (G1), for the Marketplaces section.
    pub extra_known_marketplaces: Vec<Value>,
    pub strict_known_marketplaces: Vec<Value>,
    pub blocked_marketplaces: Vec<Value>,
    pub legacy_extra: bool,
    /// `pluginConfigs` (G3), for the options form.
    pub plugin_configs: Value,
    /// CC 2.1.295: the file exists but doesn't load.
    pub parse_error: Option<String>,
}

/// `InstalledPlugin` (usePlugins.ts:16): what the live session's
/// `reload_plugins` lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstalledPlugin {
    pub name: String,
    pub path: String,
    pub source: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub display_name: Option<String>,
    /// The `userConfig` option schema (G3), for the options form.
    pub user_config: Vec<Value>,
    /// CC 2.1.336 — true when the plugin ships at least one `type: "command"`
    /// hook (read server-side on `GET /api/plugins`).
    pub has_command_hooks: bool,
}

/// `AvailablePlugin` (lib/server/plugins.ts:60): one catalog entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AvailablePlugin {
    pub marketplace: String,
    pub name: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    /// `{name?, email?} | string`.
    pub author: Option<Value>,
    pub category: Option<String>,
    pub homepage: Option<String>,
    /// `typeof p.installs === "number"`.
    pub installs: Option<f64>,
}

/// What `GET /api/plugins` answers (usePlugins.ts:63).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub scopes: Vec<ScopeView>,
    /// CC 2.1.335 — plugin id → true (required by org) / false (disabled by org).
    pub managed_plugins: BTreeMap<String, bool>,
    pub installed: Vec<InstalledPlugin>,
    /// CC 2.1.349 — true only when `installed` came from a live session's reload.
    pub installed_live: bool,
    pub installed_error: Option<String>,
    /// Why the organization's decisions may be missing.
    pub managed_not_read: Option<String>,
    pub plugin_errors: Vec<PluginLoadError>,
}

/// One row of `GET /api/sessions` as the page reads it (page.tsx:67).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionRow {
    pub id: Option<String>,
    pub cwd: Option<String>,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

fn arr(v: &Value, k: &str) -> Vec<Value> {
    v.get(k)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

impl ScopeView {
    /// A `PluginsByScope` row; `None` for a row without a known `scope`.
    pub fn from_json(v: &Value) -> Option<ScopeView> {
        let scope = Scope::parse(v.get("scope")?.as_str()?)?;
        Some(ScopeView {
            scope,
            path: s(v, "path").unwrap_or_default(),
            enabled_plugins: v
                .get("enabledPlugins")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            extra_known_marketplaces: arr(v, "extraKnownMarketplaces"),
            strict_known_marketplaces: arr(v, "strictKnownMarketplaces"),
            blocked_marketplaces: arr(v, "blockedMarketplaces"),
            legacy_extra: v.get("legacyExtra") == Some(&Value::Bool(true)),
            plugin_configs: v.get("pluginConfigs").cloned().unwrap_or(Value::Null),
            parse_error: s(v, "parseError"),
        })
    }

    /// An empty scope (the fixture's and the tests').
    pub fn empty(scope: Scope, path: &str) -> ScopeView {
        ScopeView {
            scope,
            path: path.to_owned(),
            enabled_plugins: Map::new(),
            extra_known_marketplaces: Vec::new(),
            strict_known_marketplaces: Vec::new(),
            blocked_marketplaces: Vec::new(),
            legacy_extra: false,
            plugin_configs: Value::Null,
            parse_error: None,
        }
    }

    /// The tab's count: entries that are `true` (page.tsx:164).
    pub fn on_count(&self) -> usize {
        self.enabled_plugins
            .values()
            .filter(|v| enabled_plugin_state(Some(v)) == EnabledState::On)
            .count()
    }

    /// `enabledPluginState(active?.enabledPlugins?.[id])`.
    pub fn state_of(&self, id: &str) -> EnabledState {
        enabled_plugin_state(self.enabled_plugins.get(id))
    }

    /// The tab's `title` (page.tsx:180).
    pub fn tab_title(&self) -> String {
        match &self.parse_error {
            Some(e) => format!("{} doesn't load ({e})", self.path),
            None => self.path.clone(),
        }
    }
}

impl InstalledPlugin {
    pub fn from_json(v: &Value) -> InstalledPlugin {
        InstalledPlugin {
            name: s(v, "name").unwrap_or_default(),
            path: s(v, "path").unwrap_or_default(),
            source: s(v, "source"),
            version: s(v, "version"),
            description: s(v, "description"),
            display_name: s(v, "displayName"),
            user_config: arr(v, "userConfig"),
            has_command_hooks: v.get("hasCommandHooks") == Some(&Value::Bool(true)),
        }
    }

    /// The row's id: `inst.source ?? inst.name` (page.tsx:101).
    pub fn id(&self) -> &str {
        self.source.as_deref().unwrap_or(&self.name)
    }
}

impl AvailablePlugin {
    pub fn from_json(v: &Value) -> AvailablePlugin {
        AvailablePlugin {
            marketplace: s(v, "marketplace").unwrap_or_default(),
            name: s(v, "name").unwrap_or_default(),
            display_name: s(v, "displayName"),
            description: s(v, "description"),
            author: v.get("author").filter(|a| !a.is_null()).cloned(),
            category: s(v, "category"),
            homepage: s(v, "homepage"),
            installs: v.get("installs").and_then(Value::as_f64),
        }
    }

    /// The install ref: `` `${p.name}@${p.marketplace}` `` (page.tsx:565).
    pub fn install_ref(&self) -> String {
        format!("{}@{}", self.name, self.marketplace)
    }

    /// The row's title: `p.displayName ?? p.name` (page.tsx:578).
    pub fn title(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.name)
    }

    /// `authorName` (page.tsx:567): a string author, or an object's
    /// `name`.
    pub fn author_name(&self) -> Option<String> {
        match self.author.as_ref()? {
            Value::String(a) => Some(a.clone()),
            Value::Object(o) => o.get("name").and_then(Value::as_str).map(str::to_owned),
            _ => None,
        }
    }

    /// The search's haystack, lower-cased (page.tsx:494).
    pub fn haystack(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.name,
            self.display_name.as_deref().unwrap_or(""),
            self.description.as_deref().unwrap_or(""),
            self.category.as_deref().unwrap_or(""),
            self.marketplace
        )
        .to_lowercase()
    }

    /// The installs badge's `title` (page.tsx:587).
    pub fn installs_title(&self) -> Option<String> {
        self.installs
            .map(|n| format!("{} unique installs", to_locale_string(n)))
    }
}

/// `res.json()` of `GET /api/plugins` (usePlugins.ts:63-76): the scopes,
/// managed plugin decisions, the live installed list, its error and the load errors.
pub fn listing_from_json(v: &Value) -> Listing {
    Listing {
        scopes: v
            .get("scopes")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(ScopeView::from_json).collect())
            .unwrap_or_default(),
        managed_plugins: v
            .get("managedPlugins")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_bool().map(|b| (k.clone(), b)))
                    .collect()
            })
            .unwrap_or_default(),
        installed: v
            .get("installed")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(InstalledPlugin::from_json).collect())
            .unwrap_or_default(),
        installed_live: v.get("installedLive") == Some(&Value::Bool(true)),
        installed_error: match v.get("installedError") {
            None | Some(Value::Null) => None,
            e => Some(js::to_string(e)),
        },
        managed_not_read: v
            .get("managedNotRead")
            .and_then(Value::as_str)
            .map(str::to_owned),
        plugin_errors: v
            .get("pluginErrors")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|e| serde_json::from_value(e.clone()).ok())
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// `d.plugins ?? []` of `GET /api/plugins/available` (usePlugins.ts:84).
pub fn available_from_json(v: &Value) -> Vec<AvailablePlugin> {
    v.get("plugins")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(AvailablePlugin::from_json).collect())
        .unwrap_or_default()
}

/// `GET /api/sessions` as the page reads it (page.tsx:67-74): `None` when
/// the answer isn't an array.
pub fn sessions_from_json(v: &Value) -> Option<Vec<SessionRow>> {
    Some(
        v.as_array()?
            .iter()
            .map(|r| SessionRow {
                id: s(r, "id"),
                cwd: s(r, "cwd"),
            })
            .collect(),
    )
}

/// The session the page binds (page.tsx:73): the first whose `cwd` is the
/// workspace's, or with no workspace (`cwd` empty) the first one.
pub fn pick_session(rows: Option<&[SessionRow]>, cwd: &str) -> Option<String> {
    let rows = rows?;
    let found = if cwd.is_empty() {
        rows.first()
    } else {
        rows.iter().find(|r| r.cwd.as_deref() == Some(cwd))
    };
    found.and_then(|r| r.id.clone())
}

// ---- enabled-plugin-value.ts ------------------------------------------------------

/// `EnabledPluginState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnabledState {
    On,
    Off,
    VersionList,
}

/// `enabledPluginState(value)` (enabled-plugin-value.ts:19): only `true`
/// is on; an array is a version list (off, with the engine's reason);
/// anything else is off.
pub fn enabled_plugin_state(value: Option<&Value>) -> EnabledState {
    match value {
        Some(Value::Bool(true)) => EnabledState::On,
        Some(Value::Array(_)) => EnabledState::VersionList,
        _ => EnabledState::Off,
    }
}

/// `versionListNote`'s answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionListNote {
    pub scopes: Vec<Scope>,
    pub fix_here: bool,
}

impl VersionListNote {
    /// The fix line (page.tsx:865-867).
    pub fn fix_text(&self) -> String {
        if self.fix_here {
            "Tick \u{201c}enabled here\u{201d} to set it to true.".into()
        } else {
            let tabs: Vec<&str> = self.scopes.iter().map(|s| s.label()).collect();
            format!(
                "Open the {} tab and tick \u{201c}enabled here\u{201d} to set it to true.",
                tabs.join(" or ")
            )
        }
    }
}

/// `versionListNote(versionListIn, enabledIn, activeScope)`
/// (enabled-plugin-value.ts:42): `None` when no scope holds a version list,
/// or when a scope of higher precedence turns the plugin on.
pub fn version_list_note(
    version_list_in: &[Scope],
    enabled_in: &[Scope],
    active: Scope,
) -> Option<VersionListNote> {
    let top = version_list_in.iter().map(|s| s.precedence()).max()?;
    if enabled_in.iter().any(|s| s.precedence() > top) {
        return None;
    }
    Some(VersionListNote {
        scopes: version_list_in.to_vec(),
        fix_here: version_list_in.contains(&active),
    })
}

// ---- the merged rows (page.tsx:90-114) ---------------------------------------------

/// One row of the installed list.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub installed: Option<InstalledPlugin>,
    /// The scopes whose entry is `true`.
    pub enabled_in: Vec<Scope>,
    /// CC 2.1.323: the scopes whose entry is a version list.
    pub version_list_in: Vec<Scope>,
}

impl Row {
    /// The row's name (page.tsx:813).
    pub fn title(&self) -> &str {
        match &self.installed {
            Some(i) => i.display_name.as_deref().unwrap_or(&i.name),
            None => &self.id,
        }
    }

    /// The source line, when it isn't the name (page.tsx:823).
    pub fn source_line(&self) -> Option<&str> {
        let i = self.installed.as_ref()?;
        i.source
            .as_deref()
            .filter(|s| !s.is_empty() && *s != i.name)
    }

    /// The version badge: `v<version>` for a non-empty version.
    pub fn version_badge(&self) -> Option<String> {
        let v = self.installed.as_ref()?.version.as_deref()?;
        (!v.is_empty()).then(|| format!("v{v}"))
    }

    /// "configured but not installed" (page.tsx:840): turned on, not
    /// loaded.
    pub fn configured_not_installed(&self) -> bool {
        self.installed.is_none() && !self.enabled_in.is_empty()
    }
}

/// `merged` (page.tsx:100): the live installed plugins by id, joined by
/// every scope's non-off entries, sorted by `localeCompare` of the id.
pub fn merged(installed: &[InstalledPlugin], scopes: &[ScopeView]) -> Vec<Row> {
    merged_with_managed(installed, scopes, &BTreeMap::new())
}

/// `merged` with managed plugin decisions (CC 2.1.335, page.tsx:100-130):
/// a plugin the org requires gets a row even when nothing else mentions it;
/// an org-disabled one only badges a row that already exists.
pub fn merged_with_managed(
    installed: &[InstalledPlugin],
    scopes: &[ScopeView],
    managed_plugins: &BTreeMap<String, bool>,
) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for inst in installed {
        let id = inst.id().to_owned();
        let row = Row {
            id: id.clone(),
            installed: Some(inst.clone()),
            enabled_in: Vec::new(),
            version_list_in: Vec::new(),
        };
        // `map.set` keeps the first key's place.
        match rows.iter_mut().find(|r| r.id == id) {
            Some(r) => *r = row,
            None => rows.push(row),
        }
    }
    for s in scopes {
        for (pid, value) in &s.enabled_plugins {
            let state = enabled_plugin_state(Some(value));
            if state == EnabledState::Off {
                continue;
            }
            let i = match rows.iter().position(|r| &r.id == pid) {
                Some(i) => i,
                None => {
                    rows.push(Row {
                        id: pid.clone(),
                        installed: None,
                        enabled_in: Vec::new(),
                        version_list_in: Vec::new(),
                    });
                    rows.len() - 1
                }
            };
            match state {
                EnabledState::On => rows[i].enabled_in.push(s.scope),
                _ => rows[i].version_list_in.push(s.scope),
            }
        }
    }
    for (pid, &decision) in managed_plugins {
        if decision && !rows.iter().any(|r| &r.id == pid) {
            rows.push(Row {
                id: pid.clone(),
                installed: None,
                enabled_in: Vec::new(),
                version_list_in: Vec::new(),
            });
        }
    }
    rows.sort_by(|a, b| claudius_core::collate::locale_compare(&a.id, &b.id));
    rows
}

/// `installedRefs` (legacy): the merged ids holding an `@`.
pub fn installed_refs(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .filter(|r| r.id.contains('@'))
        .map(|r| r.id.clone())
        .collect()
}

// ---- managed-plugins.ts (CC 2.1.335) -----------------------------------------------

pub const ORG_REQUIRED_LABEL: &str = "Required by organization";
pub const ORG_DISABLED_LABEL: &str = "Disabled by organization";

/// Tooltip on the disabled toggle for an org-decided plugin (managed-plugins.ts:54).
pub fn org_decision_tooltip(decision: bool) -> &'static str {
    if decision {
        "Your organization's managed settings require this plugin, so it stays on whatever this scope says."
    } else {
        "Your organization's managed settings disable this plugin, so it stays off whatever this scope says."
    }
}

/// The 409 message for an org-decided plugin toggle (managed-plugins.ts:61).
pub fn org_decision_toggle_error(plugin_id: &str, decision: bool) -> String {
    if decision {
        format!(
            "{plugin_id} is required by your organization's managed settings, so it can't be turned off here. The settings file was not changed."
        )
    } else {
        format!(
            "{plugin_id} is disabled by your organization's managed settings, so it can't be turned on here. The settings file was not changed."
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrgBadge {
    pub decision: bool,
    pub label: &'static str,
    pub title: &'static str,
}

/// `PluginRowState` (managed-plugins.ts:67): what a plugin row shows, given
/// the file-scope state and the org's decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRowState {
    pub checked: bool,
    pub toggle_disabled: bool,
    pub enabled_badges: Vec<Scope>,
    pub allow_version_note: bool,
    pub effective_on: bool,
    pub org_badge: Option<OrgBadge>,
}

impl PluginRowState {
    /// The toggle's label (page.tsx:954-958).
    pub fn toggle_label(&self) -> &'static str {
        match &self.org_badge {
            Some(_) if self.checked => "on (organization)",
            Some(_) => "off (organization)",
            None => "enabled here",
        }
    }
}

/// `pluginRowState` (managed-plugins.ts:82).
pub fn plugin_row_state(
    enabled_in_scope: bool,
    enabled_in: &[Scope],
    org_decision: Option<bool>,
) -> PluginRowState {
    match org_decision {
        None => PluginRowState {
            checked: enabled_in_scope,
            toggle_disabled: false,
            enabled_badges: enabled_in.to_vec(),
            allow_version_note: true,
            effective_on: !enabled_in.is_empty(),
            org_badge: None,
        },
        Some(decision) => PluginRowState {
            checked: decision,
            toggle_disabled: true,
            enabled_badges: if decision {
                enabled_in.to_vec()
            } else {
                Vec::new()
            },
            allow_version_note: false,
            effective_on: decision,
            org_badge: Some(OrgBadge {
                decision,
                label: if decision {
                    ORG_REQUIRED_LABEL
                } else {
                    ORG_DISABLED_LABEL
                },
                title: org_decision_tooltip(decision),
            }),
        },
    }
}

// ---- plugin-install-state.ts (CC 2.1.349) ------------------------------------------

/// `installedPluginRefs` (plugin-install-state.ts:33): which plugin refs
/// (`name@marketplace`) the Available list treats as installed (hides Install).
///
/// With a live loaded list (`live`), a ref counts as installed when:
/// - the engine actually loaded it,
/// - it is explicitly switched off (`false` / version-list) in some scope or
///   disabled by the org, or
/// - it failed to load (`plugin_errors`).
///
/// Merely enabling it (or the org requiring it) no longer counts.
///
/// Without a live list, anything a settings scope or the org mentions counts.
pub fn installed_plugin_refs(
    live: bool,
    loaded: &[InstalledPlugin],
    scopes: &[ScopeView],
    managed_plugins: &BTreeMap<String, bool>,
    plugin_errors: &[PluginLoadError],
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut add = |id: &str| {
        if id.contains('@') {
            out.insert(id.to_owned());
        }
    };
    for p in loaded {
        add(p.id());
    }
    for s in scopes {
        for (id, value) in &s.enabled_plugins {
            let state = enabled_plugin_state(Some(value));
            if !live || state != EnabledState::On {
                add(id);
            }
        }
    }
    for (id, &decision) in managed_plugins {
        if !live || !decision {
            add(id);
        }
    }
    for e in plugin_errors {
        add(&e.plugin);
    }
    out
}

// ---- Discover load-failure & empty-search states (CC 2.1.331) ----------------------

/// The Discover load-failure line (page.tsx:603).
pub fn available_error_text(error: &str) -> String {
    format!("Couldn't load the available plugins: {error}. Refresh to try again.")
}

/// The Discover no-match line (page.tsx:611-613).
pub fn available_no_match_text(query: &str, category: Option<&str>) -> String {
    let q = js::trim(query);
    let cat = category.filter(|c| !c.is_empty());
    if !q.is_empty() {
        match cat {
            Some(c) => format!("No plugins match \"{q}\" in {c}."),
            None => format!("No plugins match \"{q}\"."),
        }
    } else {
        format!("No plugins in {}.", cat.unwrap_or("this list"))
    }
}

// ---- the catalog (page.tsx:483-497) ----------------------------------------------

/// `[...set].sort()` of the truthy categories: UTF-16 code unit order.
pub fn categories(plugins: &[AvailablePlugin]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in plugins {
        if let Some(c) = p.category.as_deref().filter(|c| !c.is_empty())
            && !out.iter().any(|o| o == c)
        {
            out.push(c.to_owned());
        }
    }
    out.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    out
}

/// `filtered` (page.tsx:489): the category's entries whose haystack holds
/// the trimmed, lower-cased query.
pub fn filter_available<'a>(
    plugins: &'a [AvailablePlugin],
    query: &str,
    category: Option<&str>,
) -> Vec<&'a AvailablePlugin> {
    let q = js::trim(query).to_lowercase();
    plugins
        .iter()
        .filter(|p| {
            if let Some(c) = category.filter(|c| !c.is_empty())
                && p.category.as_deref() != Some(c)
            {
                return false;
            }
            q.is_empty() || p.haystack().contains(&q)
        })
        .collect()
}

/// `Number.prototype.toFixed(digits)`: the exact value rounded, a tie to
/// the larger magnitude.
pub fn to_fixed(x: f64, digits: u32) -> String {
    let (sign, a) = if x < 0.0 { ("-", -x) } else { ("", x + 0.0) };
    if a.is_infinite() {
        return format!("{sign}Infinity");
    }
    if a >= 1e21 {
        return format!("{sign}{}", js::number_to_string(a));
    }
    // A tie is `a = j / 2^(digits + 1)` with `j` odd.
    let scaled = a * 2f64.powi(digits as i32 + 1);
    let body = if scaled.fract() == 0.0 && scaled % 2.0 == 1.0 {
        let n = ((scaled as u128) * 5u128.pow(digits)).div_ceil(2);
        let s = format!("{n:0>width$}", width = digits as usize + 1);
        let (int, frac) = s.split_at(s.len() - digits as usize);
        if digits == 0 {
            int.to_owned()
        } else {
            format!("{int}.{frac}")
        }
    } else {
        format!("{a:.prec$}", prec = digits as usize)
    };
    format!("{sign}{body}")
}

/// `.toFixed(1).replace(/\.0$/, "")`.
fn one_place(x: f64) -> String {
    let s = to_fixed(x, 1);
    s.strip_suffix(".0").map(str::to_owned).unwrap_or(s)
}

/// `formatInstalls(n)` (page.tsx:682): 1.2k, 12k, 510k, 1.5M.
pub fn format_installs(n: f64) -> String {
    if n >= 1_000_000.0 {
        format!("{}M", one_place(n / 1_000_000.0))
    } else if n >= 10_000.0 {
        // `Math.round` of a value of 10 or more: half up.
        format!("{}k", js::number_to_string((n / 1_000.0 + 0.5).floor()))
    } else if n >= 1_000.0 {
        format!("{}k", one_place(n / 1_000.0))
    } else {
        js::number_to_string(n)
    }
}

/// `n.toLocaleString()` in en-US: the integer part grouped by threes, at
/// most three decimals (rounded half away from zero), trailing zeros
/// dropped.
pub fn to_locale_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n < 0.0 { "-\u{221e}" } else { "\u{221e}" }.into();
    }
    let neg = n < 0.0;
    let fixed = to_fixed(n.abs(), 3);
    let (int, frac) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let frac = frac.trim_end_matches('0');
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let body = if frac.is_empty() {
        grouped
    } else {
        format!("{grouped}.{frac}")
    };
    if neg && body != "0" {
        format!("-{body}")
    } else {
        body
    }
}

// ---- plugin-ref-lint.ts: lintPluginRef ---------------------------------------------

/// `NAME_RE`: `/^[a-zA-Z0-9][a-zA-Z0-9._-]*$/`.
pub fn is_plugin_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && b.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

fn bad_plugin_name(name: &str) -> String {
    format!(
        "\u{201c}{name}\u{201d} isn't a valid plugin name \u{2014} use letters, digits, \u{201c}.\u{201d}, \u{201c}-\u{201d}, or \u{201c}_\u{201d} (starting with a letter or digit)."
    )
}

/// `lintPluginRef(ref)` (plugin-ref-lint.ts:35): why the install form's
/// ref would be refused, or `None`. It still sends as typed.
pub fn lint_plugin_ref(r: &str) -> Option<String> {
    let trimmed = js::trim(r);
    if trimmed.is_empty() {
        return None;
    }
    // `/^(\S+)\s+--marketplace(?:\s+(\S+))?$/`: on a trimmed string, the
    // whitespace-split tokens `[ref, "--marketplace"]` or
    // `[ref, "--marketplace", source]`.
    let tokens: Vec<&str> = trimmed
        .split(js::is_whitespace)
        .filter(|t| !t.is_empty())
        .collect();
    if (tokens.len() == 2 || tokens.len() == 3) && tokens[1] == "--marketplace" {
        let name = tokens[0].split('@').next().unwrap_or("");
        if !is_plugin_name(name) {
            return Some(bad_plugin_name(name));
        }
        if tokens.len() == 2 {
            return Some(
                "Missing a marketplace source after \u{201c}--marketplace\u{201d}.".into(),
            );
        }
        return None;
    }
    if trimmed.chars().any(js::is_whitespace) {
        return Some("A plugin reference can't contain spaces.".into());
    }
    let parts: Vec<&str> = trimmed.split('@').collect();
    let name = parts[0];
    let marketplace = parts.get(1);
    if name.is_empty() {
        return Some("Missing plugin name before \u{201c}@\u{201d}.".into());
    }
    if !is_plugin_name(name) {
        return Some(bad_plugin_name(name));
    }
    if let Some(m) = marketplace {
        if m.is_empty() {
            return Some("Missing marketplace name after \u{201c}@\u{201d}.".into());
        }
        if !is_plugin_name(m) {
            return Some(format!(
                "\u{201c}{m}\u{201d} isn't a valid marketplace name \u{2014} use letters, digits, \u{201c}.\u{201d}, \u{201c}-\u{201d}, or \u{201c}_\u{201d}."
            ));
        }
    }
    None
}

/// `composedRef` (page.tsx:313): the ref, with ` --marketplace <source>`
/// when a source is typed.
pub fn composed_ref(draft: &str, source: &str) -> String {
    let (d, src) = (js::trim(draft), js::trim(source));
    if src.is_empty() {
        d.to_owned()
    } else {
        format!("{d} --marketplace {src}")
    }
}

/// The install form's success line (page.tsx:349).
pub fn sent_message(r: &str) -> String {
    format!("Installed \u{201c}{r}\u{201d}. The list refreshes automatically.")
}

/// What `install` sends to the chat: `` `/plugin install ${ref.trim()}` ``
/// (usePlugins.ts:212).
pub fn install_text(r: &str) -> String {
    format!("/plugin install {}", js::trim(r))
}

// ---- parse-init.ts: describeManagedLock --------------------------------------------

const MANAGED_LOCK_FIELD_MAX: usize = 120;

/// `cleanLockText(s)` (parse-init.ts:43): control and bidi-override
/// characters stripped, cut at 120 UTF-16 units plus `…`.
pub fn clean_lock_text(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .filter(|&c| {
            !matches!(c,
                '\u{0}'..='\u{1f}'
                | '\u{7f}'..='\u{9f}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}')
        })
        .collect();
    let units: Vec<u16> = cleaned.encode_utf16().collect();
    if units.len() > MANAGED_LOCK_FIELD_MAX {
        // A pair cut in half is U+FFFD here (a lone surrogate in JS).
        format!(
            "{}\u{2026}",
            String::from_utf16_lossy(&units[..MANAGED_LOCK_FIELD_MAX])
        )
    } else {
        cleaned
    }
}

/// `describeManagedLock(lock)` (parse-init.ts:54).
pub fn describe_managed_lock(lock: &PluginManagedLock) -> String {
    let name = clean_lock_text(&lock.name);
    let id = match &lock.marketplace {
        Some(m) if !m.is_empty() => format!("{name}@{}", clean_lock_text(m)),
        _ => name,
    };
    if lock.plugin_enabled {
        format!("Managed settings enable {id}, so this local copy is not accepted as that plugin.")
    } else {
        format!("Managed settings turn {id} off, so no local copy of that plugin may load.")
    }
}

/// The load-errors heading (page.tsx:741).
pub fn load_errors_heading(n: usize) -> String {
    format!(
        "Plugin load {} ({n})",
        if n == 1 { "error" } else { "errors" }
    )
}

/// The settings-invalid banner's title and body (page.tsx:713-720).
pub fn settings_invalid_title(scope: Scope) -> String {
    format!("{} settings file doesn't load", scope.label())
}

pub fn settings_invalid_body(reason: &str) -> String {
    format!(
        "{reason}. Plugins and marketplaces in this scope are shown empty, and enabling, disabling, adding a marketplace or changing plugin options here is refused until the file is fixed \u{2014} Claudius won't overwrite it."
    )
}

/// The install form's user-settings line (page.tsx:410-412).
pub fn install_settings_invalid(path: &str, reason: &str) -> String {
    format!(
        "Installs are recorded in {path}, which doesn't load ({reason}). Fix it first, or the plugin won't be enabled."
    )
}
