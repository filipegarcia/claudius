//! [`FixturePluginsData`]: the page's data from memory, for the tests and
//! the screenshots. It keeps each scope's settings, the live installed
//! list, the catalog, the sessions and every call; a toggle writes the
//! scope's `enabledPlugins` as the route does, and an option edit its
//! `pluginConfigs` (`setPluginOption`); a marketplace change edits the
//! scope's redacted views as the route's read would show them after the
//! write, with the route's refusals. Reads and writes can be
//! made to fail, and the list and install answers held back (to see
//! "loading…" and "Sending…").

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use claudius_core::plugins::{PluginLoadError, PluginManagedLock};
use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Value, json};

use crate::data::{PluginsData, Reply};
use crate::marketplaces::{self, Op, Policy, SourceView};
use crate::types::{AvailablePlugin, InstalledPlugin, Listing, Scope, ScopeView, SessionRow};

/// The demo workspace's root.
pub const DEMO_CWD: &str = "/Users/demo/src/claudius";
/// The demo home.
pub const DEMO_HOME: &str = "/Users/demo";
/// The demo workspace's live session.
pub const DEMO_SESSION: &str = "5b0d6c2e-3f4a-4e1b-9a7c-2d8e1f0a9b31";

/// A request the page made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    Sessions,
    List {
        cwd: String,
        session_id: Option<String>,
    },
    Available,
    Toggle {
        scope: Scope,
        cwd: String,
        plugin_id: String,
        enabled: bool,
    },
    SetOption {
        scope: Scope,
        cwd: String,
        plugin_id: String,
        name: String,
        /// `None`: a clear (no `value` key).
        value: Option<Value>,
    },
    Marketplace {
        scope: Scope,
        cwd: String,
        op: Op,
    },
    Reload {
        session_id: String,
    },
    Install {
        session_id: String,
        text: String,
    },
}

/// The answers that can be held back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// The session lookup.
    Sessions,
    List,
    Install,
    Available,
    Market,
}

struct State {
    scopes: Vec<ScopeView>,
    managed_plugins: BTreeMap<String, bool>,
    installed: Vec<InstalledPlugin>,
    installed_live: Option<bool>,
    installed_error: Option<String>,
    plugin_errors: Vec<PluginLoadError>,
    available: Vec<AvailablePlugin>,
    sessions: Option<Vec<SessionRow>>,
    list_error: Option<String>,
    available_error: Option<String>,
    toggle_reply: Option<Reply>,
    option_reply: Option<Reply>,
    market_reply: Option<Reply>,
    install_reply: Option<Reply>,
    reload_ok: bool,
    held: Vec<(Gate, oneshot::Sender<()>)>,
    holding: Vec<Gate>,
    calls: Vec<Call>,
}

/// See the module docs. Clones share their state.
#[derive(Clone)]
pub struct FixturePluginsData {
    state: Arc<Mutex<State>>,
}

impl Default for FixturePluginsData {
    fn default() -> Self {
        Self::empty()
    }
}

/// The three demo scopes' paths.
pub fn scope_path(scope: Scope) -> String {
    match scope {
        Scope::User => format!("{DEMO_HOME}/.claude/settings.json"),
        Scope::Project => format!("{DEMO_CWD}/.claude/settings.json"),
        Scope::Local => format!("{DEMO_CWD}/.claude/settings.local.json"),
    }
}

/// An installed plugin of the demo cache.
pub fn installed(name: &str, marketplace: &str) -> InstalledPlugin {
    InstalledPlugin {
        name: name.to_owned(),
        path: format!("{DEMO_HOME}/.claude/plugins/cache/{marketplace}/{name}"),
        source: Some(format!("{name}@{marketplace}")),
        ..Default::default()
    }
}

/// The demo linter's `userConfig`, as the route lists it
/// (`parseUserConfig`): one option of each kind, and a sensitive one.
pub fn demo_options() -> Vec<Value> {
    vec![
        json!({"name": "severity", "type": "enum", "title": "Severity",
               "description": "What a finding fails the commit with.",
               "default": "warning", "options": ["error", "warning", "off"], "sensitive": false}),
        json!({"name": "fix", "type": "boolean", "title": "Fix on commit",
               "description": "Apply the safe fixes before committing.",
               "default": false, "sensitive": false}),
        json!({"name": "maxWarnings", "type": "number", "title": "Max warnings",
               "default": 20, "sensitive": false}),
        json!({"name": "configPath", "type": "string",
               "description": "A config file other than the workspace's.", "sensitive": false}),
        json!({"name": "apiToken", "type": "string", "title": "API token",
               "description": "The hosted rule set's token.", "sensitive": true}),
    ]
}

/// A redacted source view, as `redactSource` lists it.
pub fn source_view(kind: &str, label: &str) -> Value {
    json!({"kind": kind, "label": label, "headerKeys": [], "hasHeadersHelper": false})
}

/// A named (extra) view.
pub fn extra_view(name: &str, kind: &str, label: &str) -> Value {
    json!({"name": name, "kind": kind, "label": label, "headerKeys": [], "hasHeadersHelper": false})
}

/// A legacy string entry of `extraKnownMarketplaces`, as
/// `readExtraMarketplaces` lists it.
pub fn legacy_extra_view(label: &str) -> Value {
    json!({"name": label, "kind": "legacy", "label": label, "headerKeys": [],
           "hasHeadersHelper": false, "legacy": true})
}

/// What the route does with a marketplace change, on the scope's views:
/// the views its next read lists, and its refusals (the 400's `error`).
fn apply_market(v: &mut ScopeView, op: &Op) -> Reply {
    use claudius_core::plugins as core;
    match op {
        Op::AddExtra { name, source } => {
            // `addExtraMarketplace`'s checks, over what is stored: the
            // legacy array, or an object with these names.
            let raw = if v.legacy_extra {
                json!([])
            } else {
                Value::Object(
                    v.extra_known_marketplaces
                        .iter()
                        .filter_map(|e| e.get("name")?.as_str())
                        .map(|n| (n.to_owned(), json!({})))
                        .collect(),
                )
            };
            match core::add_extra_entry(Some(&raw), name, source) {
                Err(e) => Reply::Failed(e),
                Ok(_) => {
                    let mut view = serde_json::Map::new();
                    view.insert("name".into(), claudius_agent::js::trim(name).into());
                    view.extend(core::redact_source(Some(source)));
                    v.extra_known_marketplaces.push(Value::Object(view));
                    Reply::Ok
                }
            }
        }
        Op::RemoveExtra { name } => {
            v.extra_known_marketplaces
                .retain(|e| e.get("name").and_then(Value::as_str) != Some(name));
            // An emptied container drops the key: no legacy array is left.
            if v.extra_known_marketplaces.is_empty() {
                v.legacy_extra = false;
            }
            Reply::Ok
        }
        Op::RemovePolicy {
            list,
            index,
            expected,
        } => {
            let views = match list {
                Policy::Strict => &mut v.strict_known_marketplaces,
                Policy::Blocked => &mut v.blocked_marketplaces,
            };
            match views.get(*index).map(SourceView::from_json) {
                Some(current) if marketplaces::policy_entry_matches(&current, expected) => {
                    views.remove(*index);
                    Reply::Ok
                }
                _ => Reply::Conflict(
                    "That marketplace entry changed since it was shown — nothing was removed."
                        .into(),
                ),
            }
        }
    }
}

/// A catalog entry.
pub fn entry(marketplace: &str, name: &str, category: Option<&str>) -> AvailablePlugin {
    AvailablePlugin {
        marketplace: marketplace.to_owned(),
        name: name.to_owned(),
        category: category.map(str::to_owned),
        ..Default::default()
    }
}

impl FixturePluginsData {
    /// Three empty scopes, nothing installed, an empty catalog and no
    /// session.
    pub fn empty() -> Self {
        FixturePluginsData {
            state: Arc::new(Mutex::new(State {
                scopes: Scope::ALL
                    .iter()
                    .map(|&s| ScopeView::empty(s, &scope_path(s)))
                    .collect(),
                managed_plugins: BTreeMap::new(),
                installed: Vec::new(),
                installed_live: None,
                installed_error: None,
                plugin_errors: Vec::new(),
                available: Vec::new(),
                sessions: Some(Vec::new()),
                list_error: None,
                available_error: None,
                toggle_reply: None,
                option_reply: None,
                market_reply: None,
                install_reply: None,
                reload_ok: true,
                held: Vec::new(),
                holding: Vec::new(),
                calls: Vec::new(),
            })),
        }
    }

    /// A live session on the demo workspace; four installed plugins (a
    /// version, a description, one with options, a local one whose source
    /// isn't a marketplace ref), one turned on but not installed, one
    /// whose user entry is a version list; a catalog of eight in four
    /// categories; and two load errors, one held by managed settings.
    pub fn demo() -> Self {
        let f = Self::empty();
        f.set_sessions(Some(vec![
            SessionRow {
                id: Some("0f9e8d7c-other".into()),
                cwd: Some("/Users/demo/src/docs-site".into()),
            },
            SessionRow {
                id: Some(DEMO_SESSION.into()),
                cwd: Some(DEMO_CWD.into()),
            },
        ]));
        f.with(|s| {
            s.installed = vec![
                InstalledPlugin {
                    version: Some("1.4.2".into()),
                    display_name: Some("Frontend design".into()),
                    description: Some(
                        "Distinctive, production-grade interfaces: typography, color and motion that avoid the generic look.".into(),
                    ),
                    ..installed("frontend-design", "claude-plugins-official")
                },
                InstalledPlugin {
                    version: Some("0.9.0".into()),
                    ..installed("commit-commands", "claude-plugins-official")
                },
                InstalledPlugin {
                    description: Some("Lints the workspace before each commit.".into()),
                    user_config: demo_options(),
                    ..installed("linter", "acme-tools")
                },
                InstalledPlugin {
                    name: "scratch-tools".into(),
                    path: format!("{DEMO_CWD}/.claude/plugins/scratch-tools"),
                    source: None,
                    ..Default::default()
                },
            ];
            let user = &mut s.scopes[0];
            user.enabled_plugins.insert(
                "frontend-design@claude-plugins-official".into(),
                Value::Bool(true),
            );
            user.enabled_plugins
                .insert("linter@acme-tools".into(), json!(["1.2.0"]));
            user.enabled_plugins
                .insert("commit-commands@claude-plugins-official".into(), json!(false));
            // The linter's options set so far, in the user scope.
            user.plugin_configs = json!({
                "linter@acme-tools": {"options": {"severity": "error", "fix": true}}
            });
            // The user's marketplaces: two named ones (one with auth
            // headers and a helper), an allowed host and two blocked
            // sources, one of them a legacy string.
            user.extra_known_marketplaces = vec![
                extra_view("acme-tools", "github", "acme/claude-plugins"),
                json!({"name": "corp-internal", "kind": "url",
                       "label": "https://plugins.corp.example/marketplace.json",
                       "headerKeys": ["Authorization", "X-Team"], "hasHeadersHelper": true}),
            ];
            user.strict_known_marketplaces =
                vec![source_view("hostPattern", "*.corp.example")];
            user.blocked_marketplaces = vec![
                source_view("github", "shady/*"),
                json!({"kind": "legacy", "label": "old-mirror", "headerKeys": [],
                       "hasHeadersHelper": false, "legacy": true}),
            ];
            let project = &mut s.scopes[1];
            project.enabled_plugins.insert(
                "commit-commands@claude-plugins-official".into(),
                Value::Bool(true),
            );
            project
                .enabled_plugins
                .insert("security-review@acme-tools".into(), Value::Bool(true));
            s.plugin_errors = vec![
                PluginLoadError {
                    plugin: "design-tokens".into(),
                    kind: "dependency-unsatisfied".into(),
                    message: "Requires plugin 'design-tokens@acme-tools', which isn't installed.".into(),
                    path: None,
                    managed_lock: None,
                },
                PluginLoadError {
                    plugin: "my-plugin".into(),
                    kind: "managed-lock".into(),
                    message: "This directory copy was not loaded.".into(),
                    path: Some(format!("{DEMO_HOME}/.claude/plugins/local/my-plugin")),
                    managed_lock: Some(PluginManagedLock {
                        plugin_enabled: true,
                        name: "my-plugin".into(),
                        marketplace: Some("corp-tools".into()),
                    }),
                },
            ];
            let off = "claude-plugins-official";
            s.available = vec![
                AvailablePlugin {
                    display_name: Some("Frontend design".into()),
                    description: Some("Distinctive, production-grade interfaces: typography, color and motion that avoid the generic look.".into()),
                    author: Some(json!({"name": "Anthropic"})),
                    homepage: Some("https://github.com/anthropics/claude-plugins-official".into()),
                    installs: Some(512_340.0),
                    ..entry(off, "frontend-design", Some("development"))
                },
                AvailablePlugin {
                    description: Some("Commit, push and open a PR in one step.".into()),
                    author: Some(json!("Anthropic")),
                    installs: Some(48_210.0),
                    ..entry(off, "commit-commands", Some("productivity"))
                },
                AvailablePlugin {
                    description: Some("Reviews the pending changes for security issues: injection, secrets, unsafe deserialization and path traversal.".into()),
                    installs: Some(1_250.0),
                    ..entry(off, "security-guidance", Some("security"))
                },
                AvailablePlugin {
                    display_name: Some("PR review toolkit".into()),
                    description: Some("Specialized review agents for comments, tests, error handling, types and simplification.".into()),
                    installs: Some(2_150_000.0),
                    ..entry(off, "pr-review-toolkit", Some("development"))
                },
                AvailablePlugin {
                    description: Some("Draft and send release notes from merged pull requests.".into()),
                    installs: Some(940.0),
                    ..entry(off, "release-notes", Some("productivity"))
                },
                AvailablePlugin {
                    description: Some("Data visualization: charts, dashboards and palettes that read as one system.".into()),
                    ..entry(off, "dataviz", Some("design"))
                },
                AvailablePlugin {
                    description: Some("Lints the workspace before each commit.".into()),
                    author: Some(json!({"name": "Acme", "email": "tools@acme.dev"})),
                    homepage: Some("https://acme.dev/plugins/linter".into()),
                    ..entry("acme-tools", "linter", Some("development"))
                },
                AvailablePlugin {
                    description: Some("A security review agent for the acme stack.".into()),
                    ..entry("acme-tools", "security-review", None)
                },
            ];
        });
        f
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    pub fn set_sessions(&self, rows: Option<Vec<SessionRow>>) {
        self.with(|s| s.sessions = rows);
    }

    pub fn set_scopes(&self, scopes: Vec<ScopeView>) {
        self.with(|s| s.scopes = scopes);
    }

    /// Changes one scope in place.
    pub fn edit_scope(&self, scope: Scope, f: impl FnOnce(&mut ScopeView)) {
        self.with(|s| {
            if let Some(v) = s.scopes.iter_mut().find(|v| v.scope == scope) {
                f(v);
            }
        });
    }

    pub fn scopes(&self) -> Vec<ScopeView> {
        self.with(|s| s.scopes.clone())
    }

    pub fn set_installed(&self, installed: Vec<InstalledPlugin>) {
        self.with(|s| s.installed = installed);
    }

    pub fn set_managed_plugins(&self, decisions: BTreeMap<String, bool>) {
        self.with(|s| s.managed_plugins = decisions);
    }

    pub fn set_installed_live(&self, live: Option<bool>) {
        self.with(|s| s.installed_live = live);
    }

    pub fn set_installed_error(&self, e: Option<&str>) {
        self.with(|s| s.installed_error = e.map(str::to_owned));
    }

    pub fn set_plugin_errors(&self, errors: Vec<PluginLoadError>) {
        self.with(|s| s.plugin_errors = errors);
    }

    pub fn set_available(&self, available: Vec<AvailablePlugin>) {
        self.with(|s| s.available = available);
    }

    /// Makes the list answer this error (`None`: answer again).
    pub fn fail_list(&self, e: Option<&str>) {
        self.with(|s| s.list_error = e.map(str::to_owned));
    }

    /// Makes the catalog answer this error (`None`: answer again).
    pub fn fail_available(&self, e: Option<&str>) {
        self.with(|s| s.available_error = e.map(str::to_owned));
    }

    /// Makes every toggle answer this (`None`: write and answer ok).
    pub fn set_toggle_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.toggle_reply = reply);
    }

    /// Makes every option edit answer this (`None`: write and answer ok).
    pub fn set_option_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.option_reply = reply);
    }

    /// Makes every marketplace change answer this (`None`: apply it and
    /// answer as the route does).
    pub fn set_market_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.market_reply = reply);
    }

    /// Makes every install answer this (`None`: ok).
    pub fn set_install_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.install_reply = reply);
    }

    /// Whether Reload answers ok.
    pub fn set_reload_ok(&self, ok: bool) {
        self.with(|s| s.reload_ok = ok);
    }

    /// Holds that kind of answer back until [`FixturePluginsData::release`].
    pub fn hold(&self, gate: Gate) {
        self.with(|s| s.holding.push(gate));
    }

    /// Lets the held answers of that kind through, and stops holding them.
    pub fn release(&self, gate: Gate) {
        let senders = self.with(|s| {
            s.holding.retain(|g| *g != gate);
            let (go, keep): (Vec<_>, Vec<_>) = s.held.drain(..).partition(|(g, _)| *g == gate);
            s.held = keep;
            go
        });
        for (_, tx) in senders {
            let _ = tx.send(());
        }
    }

    /// Lets only the latest held answer of that kind through: the earlier
    /// ones stay held, and the gate keeps holding (a newer reply landing
    /// first).
    pub fn release_newest(&self, gate: Gate) {
        let tx = self.with(|s| {
            let i = s.held.iter().rposition(|(g, _)| *g == gate)?;
            Some(s.held.remove(i).1)
        });
        if let Some(tx) = tx {
            let _ = tx.send(());
        }
    }

    /// Every request so far.
    pub fn calls(&self) -> Vec<Call> {
        self.with(|s| s.calls.clone())
    }

    pub fn clear_calls(&self) {
        self.with(|s| s.calls.clear());
    }

    fn gate(&self, gate: Gate) -> Option<oneshot::Receiver<()>> {
        self.with(|s| {
            s.holding.contains(&gate).then(|| {
                let (tx, rx) = oneshot::channel();
                s.held.push((gate, tx));
                rx
            })
        })
    }
}

impl PluginsData for FixturePluginsData {
    fn sessions(&self) -> BoxFuture<'static, Result<Option<Vec<SessionRow>>, String>> {
        let gate = self.gate(Gate::Sessions);
        let rows = self.with(|s| {
            s.calls.push(Call::Sessions);
            s.sessions.clone()
        });
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            Ok(rows)
        }
        .boxed()
    }

    fn list(
        &self,
        cwd: &str,
        session_id: Option<&str>,
    ) -> BoxFuture<'static, Result<Listing, String>> {
        let gate = self.gate(Gate::List);
        let me = self.clone();
        let live = session_id.is_some();
        self.with(|s| {
            s.calls.push(Call::List {
                cwd: cwd.to_owned(),
                session_id: session_id.map(str::to_owned),
            })
        });
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| {
                if let Some(e) = &s.list_error {
                    return Err(e.clone());
                }
                // The route lists the installed plugins and load errors of
                // a live session only.
                Ok(Listing {
                    scopes: s.scopes.clone(),
                    managed_plugins: s.managed_plugins.clone(),
                    installed: if live {
                        s.installed.clone()
                    } else {
                        Vec::new()
                    },
                    installed_live: s
                        .installed_live
                        .unwrap_or_else(|| live && s.installed_error.is_none()),
                    installed_error: if live {
                        s.installed_error.clone()
                    } else {
                        None
                    },
                    plugin_errors: if live {
                        s.plugin_errors.clone()
                    } else {
                        Vec::new()
                    },
                    managed_not_read: None,
                })
            })
        }
        .boxed()
    }

    fn available(&self) -> BoxFuture<'static, Result<Vec<AvailablePlugin>, String>> {
        let gate = self.gate(Gate::Available);
        let me = self.clone();
        self.with(|s| s.calls.push(Call::Available));
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| match &s.available_error {
                Some(e) => Err(e.clone()),
                None => Ok(s.available.clone()),
            })
        }
        .boxed()
    }

    fn toggle(
        &self,
        scope: Scope,
        cwd: &str,
        plugin_id: &str,
        enabled: bool,
    ) -> BoxFuture<'static, Reply> {
        let reply = self.with(|s| {
            s.calls.push(Call::Toggle {
                scope,
                cwd: cwd.to_owned(),
                plugin_id: plugin_id.to_owned(),
                enabled,
            });
            if let Some(r) = &s.toggle_reply {
                return r.clone();
            }
            if let Some(v) = s.scopes.iter_mut().find(|v| v.scope == scope) {
                // `setEnabled`: `true` sets it, `false` drops the key.
                if enabled {
                    v.enabled_plugins
                        .insert(plugin_id.to_owned(), Value::Bool(true));
                } else {
                    v.enabled_plugins.shift_remove(plugin_id);
                }
            }
            Reply::Ok
        });
        async move { reply }.boxed()
    }

    fn set_option(
        &self,
        scope: Scope,
        cwd: &str,
        plugin_id: &str,
        name: &str,
        value: Option<&Value>,
    ) -> BoxFuture<'static, Reply> {
        let reply = self.with(|s| {
            s.calls.push(Call::SetOption {
                scope,
                cwd: cwd.to_owned(),
                plugin_id: plugin_id.to_owned(),
                name: name.to_owned(),
                value: value.cloned(),
            });
            if let Some(r) = &s.option_reply {
                return r.clone();
            }
            if let Some(v) = s.scopes.iter_mut().find(|v| v.scope == scope) {
                // `setPluginOptionValue`: an emptied map drops the key, which
                // the listing reads back as `{}`.
                v.plugin_configs = claudius_core::plugins::set_plugin_option(
                    Some(&v.plugin_configs),
                    plugin_id,
                    name,
                    value,
                )
                .map_or_else(|| json!({}), Value::Object);
            }
            Reply::Ok
        });
        async move { reply }.boxed()
    }

    fn marketplace(&self, scope: Scope, cwd: &str, op: &Op) -> BoxFuture<'static, Reply> {
        let gate = self.gate(Gate::Market);
        let me = self.clone();
        let op = op.clone();
        let cwd = cwd.to_owned();
        self.with(|s| {
            s.calls.push(Call::Marketplace {
                scope,
                cwd,
                op: op.clone(),
            });
        });
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| {
                if let Some(r) = &s.market_reply {
                    return r.clone();
                }
                match s.scopes.iter_mut().find(|v| v.scope == scope) {
                    Some(v) => apply_market(v, &op),
                    None => Reply::Ok,
                }
            })
        }
        .boxed()
    }

    fn reload(&self, session_id: &str) -> BoxFuture<'static, Result<bool, String>> {
        let ok = self.with(|s| {
            s.calls.push(Call::Reload {
                session_id: session_id.to_owned(),
            });
            s.reload_ok
        });
        async move { Ok(ok) }.boxed()
    }

    fn install(&self, session_id: &str, text: &str) -> BoxFuture<'static, Reply> {
        let gate = self.gate(Gate::Install);
        let me = self.clone();
        self.with(|s| {
            s.calls.push(Call::Install {
                session_id: session_id.to_owned(),
                text: text.to_owned(),
            })
        });
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| s.install_reply.clone().unwrap_or(Reply::Ok))
        }
        .boxed()
    }
}
