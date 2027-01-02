//! [`FixturePermissionsData`]: the page's data from memory, for the tests
//! and the screenshots. It keeps the three files' `permissions`, the user
//! file's `autoMode`, the live sessions and their denials, and every call.
//! Reads and writes can be made to fail, the rules list, a save, the
//! auto-mode read and the session lookup held back (to see "loading…", the
//! optimistic state, and a lookup for a root the page has left land late),
//! and a rule "hand-added" to a file behind the page's back (to see a save
//! show the server's merged list).

use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value, json};

use crate::data::{Delta, PermissionsData, Reply, Save, SaveReply};
use crate::types::{self, RecentDenial, Scope, ScopedRules};
use crate::view::RouteInfo;

/// The demo workspace's root.
pub const DEMO_CWD: &str = "/Users/demo/src/claudius";
/// The workspace the tests and the screenshots show the page on
/// ([`crate::PermissionsScreen::sync`]): the shell fixture's first one, over
/// [`DEMO_CWD`].
pub const DEMO_WORKSPACE: &str = "wks_3f2a9c81d0e4";
/// The demo workspace's live session.
pub const DEMO_SESSION: &str = "5f0c2a9e-demo";

/// The route on [`DEMO_WORKSPACE`]: what the tests and the screenshots
/// sync the screen to.
pub fn demo_route() -> RouteInfo {
    RouteInfo {
        workspace: DEMO_WORKSPACE.into(),
        cwd: DEMO_CWD.into(),
    }
}

/// A request the page made.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    /// The rules read, for the workspace root `cwd` (U13g2). The fixture
    /// keeps one set of files, whatever the root.
    Rules {
        cwd: String,
    },
    /// A save; [`Save`] carries the root it names.
    Save(Save),
    AutoMode,
    AutoSave {
        key: String,
        value: Value,
        base: Option<Value>,
    },
    AutoReset,
    Sessions {
        cwd: String,
    },
    Denials {
        session_id: String,
    },
}

/// The answers that can be held back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Rules,
    Save,
    AutoMode,
    /// `GET /api/sessions` (the session lookup).
    Sessions,
    /// `GET /api/sessions/<id>/denials`.
    Denials,
}

struct State {
    /// Each scope's `permissions`, by [`Scope::ALL`]'s order.
    files: [Map<String, Value>; 3],
    auto_mode: Map<String, Value>,
    sessions: Vec<(String, String)>,
    denials: Vec<(String, Vec<RecentDenial>)>,
    rules_error: Option<String>,
    save_failure: Option<SaveReply>,
    auto_error: Option<String>,
    auto_save_failure: Option<Reply>,
    reset_failure: Option<Reply>,
    held: Vec<(Gate, oneshot::Sender<()>)>,
    holding: Vec<Gate>,
    calls: Vec<Call>,
}

/// See the module docs. Clones share their state.
#[derive(Clone)]
pub struct FixturePermissionsData {
    state: Arc<Mutex<State>>,
}

impl Default for FixturePermissionsData {
    fn default() -> Self {
        Self::empty()
    }
}

fn index(scope: Scope) -> usize {
    match scope {
        Scope::User => 0,
        Scope::Project => 1,
        Scope::Local => 2,
    }
}

/// A demo denial `min` minutes after 14:00 local time on 2026-12-06.
fn denial(tool: &str, reason: &str, min: i64) -> RecentDenial {
    use chrono::TimeZone as _;
    let at = chrono::Local
        .with_ymd_and_hms(2026, 12, 6, 14, 0, 0)
        .single()
        .map(|t| t.timestamp_millis() + min * 60_000)
        .unwrap_or(0);
    RecentDenial {
        tool_name: tool.into(),
        reason_type: reason.into(),
        at: Some(at as f64),
    }
}

impl FixturePermissionsData {
    /// No rules, no auto-mode configuration, no session.
    pub fn empty() -> Self {
        FixturePermissionsData {
            state: Arc::new(Mutex::new(State {
                files: Default::default(),
                auto_mode: Map::new(),
                sessions: Vec::new(),
                denials: Vec::new(),
                rules_error: None,
                save_failure: None,
                auto_error: None,
                auto_save_failure: None,
                reset_failure: None,
                held: Vec::new(),
                holding: Vec::new(),
                calls: Vec::new(),
            })),
        }
    }

    /// Rules in every file (some the lints flag), a block flag on in the
    /// project file, an auto-mode configuration, and the demo workspace's
    /// live session with three denials.
    pub fn demo() -> Self {
        let f = Self::empty();
        f.set_permissions(
            Scope::User,
            json!({
                "allow": ["Read", "WebFetch(domain:docs.anthropic.com)", "mcp__github__get_issue"],
                "deny": ["Bash(curl * | sh)"],
                "denyInsteadOfPrompting": false,
            }),
        );
        f.set_permissions(
            Scope::Project,
            json!({
                "allow": [
                    "Bash(npm run *)",
                    "Bash(git * main)",
                    "Edit(./src/**/*.ts)",
                    "Write(./docs/**)",
                ],
                "ask": ["Bash(git push *)", "WebFetch"],
                "deny": ["Read(./.env)", "Bash(rm -rf *)"],
                "blockReadsOutsideWorkingDirectories": true,
            }),
        );
        f.set_permissions(
            Scope::Local,
            json!({ "allow": ["Bash(PORT=* npm run dev)"] }),
        );
        f.set_auto_mode(json!({
            "environment": ["$defaults", "The claudius GitHub org and its repos", "The staging bucket s3://claudius-staging"],
            "soft_deny": ["Force-pushing to main"],
            "hard_deny": ["Deleting production data"],
        }));
        f.set_sessions(vec![(DEMO_SESSION.into(), DEMO_CWD.into())]);
        f.set_denials(
            DEMO_SESSION,
            vec![
                denial("Bash", "auto_deny", 2),
                denial("Edit", "user_denied", 9),
                denial("WebFetch", "rule", 17),
            ],
        );
        f
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    /// Sets a file's `permissions` object.
    pub fn set_permissions(&self, scope: Scope, permissions: Value) {
        let map = match permissions {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        self.with(|s| s.files[index(scope)] = map);
    }

    /// A file's `permissions` as the fixture holds it now.
    pub fn permissions(&self, scope: Scope) -> Value {
        self.with(|s| Value::Object(s.files[index(scope)].clone()))
    }

    /// Adds a rule to a file behind the page's back (a hand edit).
    pub fn hand_add(&self, scope: Scope, kind: &str, rule: &str) {
        self.with(|s| {
            let file = &mut s.files[index(scope)];
            let list = file
                .entry(kind.to_owned())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(a) = list {
                a.push(rule.into());
            }
        });
    }

    pub fn set_auto_mode(&self, config: Value) {
        let map = match config {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        self.with(|s| s.auto_mode = map);
    }

    pub fn auto_mode_config(&self) -> Map<String, Value> {
        self.with(|s| s.auto_mode.clone())
    }

    /// The live sessions: `(id, cwd)`.
    pub fn set_sessions(&self, sessions: Vec<(String, String)>) {
        self.with(|s| s.sessions = sessions);
    }

    pub fn set_denials(&self, session_id: &str, denials: Vec<RecentDenial>) {
        self.with(|s| {
            s.denials.retain(|(id, _)| id != session_id);
            s.denials.push((session_id.to_owned(), denials));
        });
    }

    /// Makes the rules read answer this error (`None`: answer again).
    pub fn fail_rules(&self, e: Option<&str>) {
        self.with(|s| s.rules_error = e.map(str::to_owned));
    }

    /// Makes every permissions save answer this (`None`: save and answer
    /// ok).
    pub fn fail_saves(&self, reply: Option<SaveReply>) {
        self.with(|s| s.save_failure = reply);
    }

    /// Makes the auto-mode read answer this error.
    pub fn fail_auto_mode(&self, e: Option<&str>) {
        self.with(|s| s.auto_error = e.map(str::to_owned));
    }

    /// Makes auto-mode saves answer this reply (`None`: save and answer ok).
    pub fn fail_auto_saves(&self, reply: Option<Reply>) {
        self.with(|s| s.auto_save_failure = reply);
    }

    /// Makes the auto-mode reset answer this reply (`None`: reset and answer ok).
    pub fn fail_reset(&self, reply: Option<Reply>) {
        self.with(|s| s.reset_failure = reply);
    }

    /// Holds that answer back until [`FixturePermissionsData::release`].
    pub fn hold(&self, gate: Gate) {
        self.with(|s| s.holding.push(gate));
    }

    /// Lets the held answers of `gate` through, and stops holding it.
    pub fn release(&self, gate: Gate) {
        let senders: Vec<_> = self.with(|s| {
            s.holding.retain(|g| *g != gate);
            let (out, keep): (Vec<_>, Vec<_>) = s.held.drain(..).partition(|(g, _)| *g == gate);
            s.held = keep;
            out
        });
        for (_, tx) in senders {
            let _ = tx.send(());
        }
    }

    /// Lets only the latest held answer of `gate` through: the earlier ones
    /// stay held, and the gate keeps holding (a newer reply landing first).
    pub fn release_newest(&self, gate: Gate) {
        let tx = self.with(|s| {
            let i = s.held.iter().rposition(|(g, _)| *g == gate)?;
            Some(s.held.remove(i).1)
        });
        if let Some(tx) = tx {
            let _ = tx.send(());
        }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.with(|s| s.calls.clone())
    }

    pub fn clear_calls(&self) {
        self.with(|s| s.calls.clear());
    }

    /// A future that waits for `gate`'s release when it is held.
    fn gate(&self, gate: Gate) -> Option<oneshot::Receiver<()>> {
        self.with(|s| {
            s.holding.contains(&gate).then(|| {
                let (tx, rx) = oneshot::channel();
                s.held.push((gate, tx));
                rx
            })
        })
    }

    fn scoped(&self) -> Result<ScopedRules, String> {
        let data = self.with(|s| {
            let mut out = Map::new();
            for scope in Scope::ALL {
                out.insert(
                    scope.as_str().into(),
                    Value::Object(s.files[index(scope)].clone()),
                );
            }
            Value::Object(out)
        });
        types::scoped_rules_from_json(&data)
    }

    /// The route's save: `applyRuleDelta` on the file's list, or the patch
    /// spread; answers the new `{ok, settings: {permissions}}`.
    fn apply(&self, save: &Save) -> Value {
        self.with(|s| {
            let file = match save {
                Save::Rule { scope, .. } | Save::Flag { scope, .. } => &mut s.files[index(*scope)],
            };
            match save {
                Save::Rule { kind, delta, .. } => {
                    let mut list: Vec<Value> = match file.get(kind.as_str()) {
                        Some(Value::Array(a)) => a.clone(),
                        _ => Vec::new(),
                    };
                    match delta {
                        Delta::Add(v) => {
                            if !list.iter().any(|r| r.as_str() == Some(v)) {
                                list.push(v.clone().into());
                            }
                        }
                        Delta::Remove(v) => list.retain(|r| r.as_str() != Some(v)),
                    }
                    file.insert(kind.as_str().into(), Value::Array(list));
                }
                Save::Flag { flag, on, .. } => {
                    file.insert(flag.key().into(), Value::Bool(*on));
                }
            }
            json!({"ok": true, "settings": {"permissions": Value::Object(file.clone())}})
        })
    }
}

impl PermissionsData for FixturePermissionsData {
    fn rules(&self, cwd: &str) -> BoxFuture<'static, Result<ScopedRules, String>> {
        let cwd = cwd.to_owned();
        self.with(|s| s.calls.push(Call::Rules { cwd }));
        let gate = self.gate(Gate::Rules);
        let this = self.clone();
        async move {
            if let Some(g) = gate {
                let _ = g.await;
            }
            match this.with(|s| s.rules_error.clone()) {
                Some(e) => Err(e),
                None => this.scoped(),
            }
        }
        .boxed()
    }

    fn save(&self, save: &Save) -> BoxFuture<'static, SaveReply> {
        self.with(|s| s.calls.push(Call::Save(save.clone())));
        let gate = self.gate(Gate::Save);
        let this = self.clone();
        let save = save.clone();
        async move {
            if let Some(g) = gate {
                let _ = g.await;
            }
            match this.with(|s| s.save_failure.clone()) {
                Some(r) => r,
                None => SaveReply::Ok(Some(this.apply(&save))),
            }
        }
        .boxed()
    }

    fn auto_mode(&self) -> BoxFuture<'static, Result<Map<String, Value>, String>> {
        self.with(|s| s.calls.push(Call::AutoMode));
        let gate = self.gate(Gate::AutoMode);
        let this = self.clone();
        async move {
            if let Some(g) = gate {
                let _ = g.await;
            }
            this.with(|s| match &s.auto_error {
                Some(e) => Err(e.clone()),
                None => Ok(s.auto_mode.clone()),
            })
        }
        .boxed()
    }

    fn update_auto_mode(
        &self,
        key: &str,
        value: &Value,
        base: Option<&Value>,
    ) -> BoxFuture<'static, Reply> {
        let reply = self.with(|s| {
            s.calls.push(Call::AutoSave {
                key: key.to_owned(),
                value: value.clone(),
                base: base.cloned(),
            });
            match s.auto_save_failure.clone() {
                Some(reply) => reply,
                None => {
                    s.auto_mode.insert(key.to_owned(), value.clone());
                    Reply::Ok
                }
            }
        });
        async move { reply }.boxed()
    }

    fn reset_auto_mode(&self) -> BoxFuture<'static, Reply> {
        let reply = self.with(|s| {
            s.calls.push(Call::AutoReset);
            match s.reset_failure.clone() {
                Some(reply) => reply,
                None => {
                    s.auto_mode.clear();
                    Reply::Ok
                }
            }
        });
        async move { reply }.boxed()
    }

    fn session_id(&self, cwd: &str) -> BoxFuture<'static, Option<String>> {
        let found = self.with(|s| {
            s.calls.push(Call::Sessions {
                cwd: cwd.to_owned(),
            });
            let arr = Value::Array(
                s.sessions
                    .iter()
                    .map(|(id, cwd)| json!({"id": id, "cwd": cwd}))
                    .collect(),
            );
            types::pick_session(&arr, cwd)
        });
        let gate = self.gate(Gate::Sessions);
        async move {
            if let Some(g) = gate {
                let _ = g.await;
            }
            found
        }
        .boxed()
    }

    fn denials(&self, session_id: &str) -> BoxFuture<'static, Result<Vec<RecentDenial>, String>> {
        let found = self.with(|s| {
            s.calls.push(Call::Denials {
                session_id: session_id.to_owned(),
            });
            s.denials
                .iter()
                .find(|(id, _)| id == session_id)
                .map(|(_, d)| d.clone())
                .unwrap_or_default()
        });
        let gate = self.gate(Gate::Denials);
        async move {
            if let Some(g) = gate {
                let _ = g.await;
            }
            Ok(found)
        }
        .boxed()
    }
}
