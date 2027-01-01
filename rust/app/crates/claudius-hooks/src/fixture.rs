//! [`FixtureHooksData`]: the page's data from memory, for the tests and the
//! screenshots. It keeps the three settings scopes and every call; the
//! list and the writes can be made to fail, and the list and add answers
//! held back (to see "loading…" and "Saving…", and a read for a root the
//! page has left land late). A root can have scopes of its own (another
//! root's settings files).

use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value, json};

use crate::data::{HooksData, Reply};
use crate::types::{ScopedHooks, SettingsScope};
use crate::view::RouteInfo;

/// The demo workspace's root.
pub const DEMO_CWD: &str = "/Users/demo/src/claudius";
/// The workspace the tests and the screenshots show the page on
/// ([`crate::HooksScreen::sync`]): the shell fixture's first one, over
/// [`DEMO_CWD`].
pub const DEMO_WORKSPACE: &str = "wks_3f2a9c81d0e4";
/// The demo home.
pub const DEMO_HOME: &str = "/Users/demo";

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
    List {
        cwd: String,
    },
    Add {
        scope: SettingsScope,
        cwd: String,
        event: String,
        group: Value,
    },
    Remove {
        scope: SettingsScope,
        cwd: String,
        event: String,
        index: usize,
    },
    SetDisabled {
        scope: SettingsScope,
        cwd: String,
        disabled: bool,
    },
}

/// The answers that can be held back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    List,
    Add,
}

struct State {
    scopes: Vec<ScopedHooks>,
    /// Roots whose read answers scopes of their own.
    roots: Vec<(String, Vec<ScopedHooks>)>,
    list_error: Option<String>,
    add_reply: Option<Reply>,
    remove_reply: Option<Reply>,
    disabled_reply: Option<Reply>,
    held: Vec<(Gate, oneshot::Sender<()>)>,
    holding: Vec<Gate>,
    calls: Vec<Call>,
}

/// See the module docs. Clones share their state.
#[derive(Clone)]
pub struct FixtureHooksData {
    state: Arc<Mutex<State>>,
}

impl Default for FixtureHooksData {
    fn default() -> Self {
        Self::empty()
    }
}

/// The settings file of a scope in the demo workspace.
pub fn path_for(scope: SettingsScope) -> String {
    match scope {
        SettingsScope::User => format!("{DEMO_HOME}/.claude/settings.json"),
        SettingsScope::Project => format!("{DEMO_CWD}/.claude/settings.json"),
        SettingsScope::Local => format!("{DEMO_CWD}/.claude/settings.local.json"),
    }
}

/// A scope's listing.
pub fn scoped(scope: SettingsScope, disable_all_hooks: bool, hooks: Value) -> ScopedHooks {
    ScopedHooks {
        scope,
        path: Some(path_for(scope)),
        disable_all_hooks,
        hooks,
    }
}

impl FixtureHooksData {
    /// No hooks in any scope.
    pub fn empty() -> Self {
        FixtureHooksData {
            state: Arc::new(Mutex::new(State {
                scopes: SettingsScope::ALL
                    .into_iter()
                    .map(|s| scoped(s, false, json!({})))
                    .collect(),
                roots: Vec::new(),
                list_error: None,
                add_reply: None,
                remove_reply: None,
                disabled_reply: None,
                held: Vec::new(),
                holding: Vec::new(),
                calls: Vec::new(),
            })),
        }
    }

    /// Hooks in each scope: a fail-closed command and an async http hook on
    /// PreToolUse, a prompt hook with a model, a background command whose
    /// `onFailure` the engine ignores, an agent hook on PermissionRequest
    /// (won't run), a legacy `{agent}` hook, an mcp_tool hook; the user
    /// scope has `disableAllHooks` set.
    pub fn demo() -> Self {
        let f = Self::empty();
        f.set_scopes(vec![
            scoped(
                SettingsScope::User,
                true,
                json!({
                    "Notification": [
                        {"hooks": [{"type": "command", "command": "terminal-notifier -message \"Claude needs you\""}]}
                    ],
                    "SessionStart": [
                        {"matcher": "startup", "hooks": [{"type": "command", "command": "~/.claude/hooks/load-context.sh", "timeout": 30}]}
                    ]
                }),
            ),
            scoped(
                SettingsScope::Project,
                false,
                json!({
                    "PreToolUse": [
                        {"matcher": "Bash", "hooks": [
                            {"type": "command", "command": "./scripts/guard-rm.sh", "timeout": 10, "onFailure": "block"}
                        ]},
                        {"matcher": "Edit|Write", "hooks": [
                            {"type": "http", "url": "https://hooks.example.com/claude", "method": "POST", "async": true, "if": "Edit(src/**)"}
                        ]}
                    ],
                    "PostToolUse": [
                        {"matcher": "", "hooks": [
                            {"type": "prompt", "prompt": "Summarize what this tool call changed in one line for the changelog, naming the files it touched.", "model": "haiku", "once": true}
                        ]}
                    ],
                    "PermissionRequest": [
                        {"matcher": "Bash", "hooks": [{"type": "agent", "prompt": "Check the command is safe to run.", "model": "haiku"}]}
                    ],
                    "Stop": [
                        {"hooks": [{"type": "command", "command": "afplay /System/Library/Sounds/Glass.aiff", "async": true, "onFailure": "block"}]}
                    ],
                    "SubagentStop": [
                        {"hooks": [{"type": "agent", "agent": "test-verifier"}]}
                    ],
                    "Notification": [
                        {"hooks": [{"type": "mcp_tool", "tool": "mcp__slack__post", "arguments": {"channel": "alerts"}}]}
                    ]
                }),
            ),
            scoped(
                SettingsScope::Local,
                false,
                json!({
                    "UserPromptSubmit": [
                        {"hooks": [{"type": "command", "command": "./scripts/redact-secrets.py", "continueOnBlock": true}]}
                    ]
                }),
            ),
        ]);
        f
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    pub fn set_scopes(&self, scopes: Vec<ScopedHooks>) {
        self.with(|s| s.scopes = scopes);
    }

    /// The scopes as the fixture holds them now.
    pub fn scopes(&self) -> Vec<ScopedHooks> {
        self.with(|s| s.scopes.clone())
    }

    /// What a read for `cwd` answers from now on, in place of the shared
    /// scopes (the writes keep changing the shared ones).
    pub fn set_root_scopes(&self, cwd: &str, scopes: Vec<ScopedHooks>) {
        self.with(|s| {
            s.roots.retain(|(c, _)| c != cwd);
            s.roots.push((cwd.to_owned(), scopes));
        });
    }

    /// Makes the list answer this error (`None`: answer again).
    pub fn fail_list(&self, e: Option<&str>) {
        self.with(|s| s.list_error = e.map(str::to_owned));
    }

    /// Makes every add answer this (`None`: append and answer ok).
    pub fn set_add_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.add_reply = reply);
    }

    /// Makes every remove answer this (`None`: remove and answer ok, or
    /// 404).
    pub fn set_remove_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.remove_reply = reply);
    }

    /// Makes every `disabled` post answer this (`None`: set it, ok).
    pub fn set_disabled_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.disabled_reply = reply);
    }

    /// Holds that kind of answer back until [`FixtureHooksData::release`].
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

    fn scope_mut(s: &mut State, scope: SettingsScope) -> &mut ScopedHooks {
        if let Some(i) = s.scopes.iter().position(|x| x.scope == scope) {
            return &mut s.scopes[i];
        }
        s.scopes.push(scoped(scope, false, json!({})));
        s.scopes.last_mut().expect("just pushed")
    }
}

impl HooksData for FixtureHooksData {
    fn list(&self, cwd: &str) -> BoxFuture<'static, Result<Vec<ScopedHooks>, String>> {
        let gate = self.gate(Gate::List);
        let me = self.clone();
        self.with(|s| {
            s.calls.push(Call::List {
                cwd: cwd.to_owned(),
            })
        });
        let cwd = cwd.to_owned();
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| match &s.list_error {
                Some(e) => Err(e.clone()),
                None => Ok(s
                    .roots
                    .iter()
                    .find(|(c, _)| *c == cwd)
                    .map_or_else(|| s.scopes.clone(), |(_, own)| own.clone())),
            })
        }
        .boxed()
    }

    fn add(
        &self,
        scope: SettingsScope,
        cwd: &str,
        event: &str,
        group: &Value,
    ) -> BoxFuture<'static, Reply> {
        let gate = self.gate(Gate::Add);
        let me = self.clone();
        self.with(|s| {
            s.calls.push(Call::Add {
                scope,
                cwd: cwd.to_owned(),
                event: event.to_owned(),
                group: group.clone(),
            })
        });
        let (event, group) = (event.to_owned(), group.clone());
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| {
                if let Some(r) = &s.add_reply {
                    return r.clone();
                }
                let sc = Self::scope_mut(s, scope);
                if !sc.hooks.is_object() {
                    sc.hooks = Value::Object(Map::new());
                }
                let hooks = sc.hooks.as_object_mut().expect("an object");
                match hooks.get_mut(&event) {
                    Some(Value::Array(items)) => items.push(group),
                    _ => {
                        hooks.insert(event, Value::Array(vec![group]));
                    }
                }
                Reply::Ok
            })
        }
        .boxed()
    }

    fn remove(
        &self,
        scope: SettingsScope,
        cwd: &str,
        event: &str,
        index: usize,
        group: Option<&Value>,
    ) -> BoxFuture<'static, Reply> {
        let group = group.cloned();
        let reply = self.with(|s| {
            s.calls.push(Call::Remove {
                scope,
                cwd: cwd.to_owned(),
                event: event.to_owned(),
                index,
            });
            if let Some(r) = &s.remove_reply {
                return r.clone();
            }
            let sc = Self::scope_mut(s, scope);
            let Some(hooks) = sc.hooks.as_object_mut() else {
                return Reply::Failed(404);
            };
            let Some(Value::Array(items)) = hooks.get_mut(event) else {
                return Reply::Failed(404);
            };
            if index >= items.len() {
                return Reply::Failed(404);
            }
            if group.is_some_and(|g| g != items[index]) {
                return Reply::Failed(409);
            }
            items.remove(index);
            if items.is_empty() {
                hooks.shift_remove(event);
            }
            Reply::Ok
        });
        async move { reply }.boxed()
    }

    fn set_disabled(
        &self,
        scope: SettingsScope,
        cwd: &str,
        disabled: bool,
    ) -> BoxFuture<'static, Reply> {
        let reply = self.with(|s| {
            s.calls.push(Call::SetDisabled {
                scope,
                cwd: cwd.to_owned(),
                disabled,
            });
            if let Some(r) = &s.disabled_reply {
                return r.clone();
            }
            Self::scope_mut(s, scope).disable_all_hooks = disabled;
            Reply::Ok
        });
        async move { reply }.boxed()
    }
}
