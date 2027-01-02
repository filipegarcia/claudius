//! [`FixtureMcpData`]: the page's data from memory, for the tests and the
//! screenshots. It keeps a server list per scope, the live session's
//! statuses, and every call; answers can be made to fail, and the list
//! and save answers held back (to see "loading…" and "Saving…").

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Value, json};

use crate::data::{McpData, McpFuture};
use crate::types::{ConfiguredServer, LiveStatus, McpConfigFileError, McpList, Scope};
use crate::view::RouteInfo;

/// The demo session's id.
pub const DEMO_SESSION: &str = "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40";
/// The demo workspace's root.
pub const DEMO_CWD: &str = "/Users/demo/src/claudius";
/// The demo workspace's id (the shell fixture's first workspace).
pub const DEMO_WORKSPACE: &str = "wks_3f2a9c81d0e4";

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
    Sessions,
    List {
        cwd: String,
        session: Option<String>,
    },
    Upsert {
        scope: Scope,
        cwd: String,
        name: String,
        config: Value,
    },
    Remove {
        scope: String,
        cwd: String,
        name: String,
    },
    Reconnect {
        name: String,
        session: String,
    },
    SignIn {
        name: String,
        session: String,
    },
    FinishSignIn {
        name: String,
        session: String,
        callback: String,
    },
    Toggle {
        name: String,
        session: String,
        enabled: bool,
    },
}

/// The page a sign-in opens.
pub const DEMO_SIGN_IN: &str = "https://mcp.linear.app/authorize?client_id=demo";

/// The answers that can be held back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Sessions,
    List,
    Upsert,
    Reconnect,
}

struct State {
    sessions: Value,
    servers: Vec<ConfiguredServer>,
    config_file_errors: Vec<McpConfigFileError>,
    status: Vec<Value>,
    status_error: Option<String>,
    list_error: Option<String>,
    sessions_error: Option<String>,
    upsert_error: Option<String>,
    remove_override: Option<Result<(), String>>,
    reconnect_error: Option<String>,
    reconnect_errors: HashMap<String, String>,
    sign_in: Result<Option<String>, String>,
    finish_sign_in: Result<(), String>,
    toggle_ok: bool,
    held: Vec<(Gate, oneshot::Sender<()>)>,
    holding: Vec<Gate>,
    calls: Vec<Call>,
}

/// See the module docs. Clones share their state.
#[derive(Clone)]
pub struct FixtureMcpData {
    state: Arc<Mutex<State>>,
}

impl Default for FixtureMcpData {
    fn default() -> Self {
        Self::empty()
    }
}

impl FixtureMcpData {
    /// No servers, no live session.
    pub fn empty() -> Self {
        FixtureMcpData {
            state: Arc::new(Mutex::new(State {
                sessions: json!([]),
                servers: Vec::new(),
                config_file_errors: Vec::new(),
                status: Vec::new(),
                status_error: None,
                list_error: None,
                sessions_error: None,
                upsert_error: None,
                remove_override: None,
                reconnect_error: None,
                reconnect_errors: HashMap::new(),
                sign_in: Ok(Some(DEMO_SIGN_IN.into())),
                finish_sign_in: Ok(()),
                toggle_ok: true,
                held: Vec::new(),
                holding: Vec::new(),
                calls: Vec::new(),
            })),
        }
    }

    /// A workspace with servers in every scope, a live session in it, and
    /// a status of each kind.
    pub fn demo() -> Self {
        let f = Self::empty();
        f.set_sessions(json!([
            {"id": "0b9e4c11-7d2a-4f3e-9c55-1a2b3c4d5e6f", "cwd": "/Users/demo/src/other"},
            {"id": DEMO_SESSION, "cwd": DEMO_CWD}
        ]));
        let server = |scope: &str, name: &str, config: Value, warnings: &[&str]| {
            let mut s = ConfiguredServer::new(scope, name, config);
            s.warnings = warnings.iter().map(|w| (*w).to_owned()).collect();
            s
        };
        f.set_servers(vec![
            server(
                "user",
                "github",
                json!({"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github"], "env": {"GITHUB_TOKEN": "${GITHUB_TOKEN}"}}),
                &[],
            ),
            server(
                "project",
                "linear",
                json!({"type": "http", "url": "https://mcp.linear.app/mcp"}),
                &[],
            ),
            server(
                "user",
                "docs",
                json!({"command": "npx", "args": ["-y", "docs-mcp-server", "--port", "0"]}),
                &[],
            ),
            server(
                "project",
                "postgres",
                json!({"type": "stdio", "command": "uvx ", "args": ["mcp-server-postgres", "postgresql://localhost/dev"]}),
                &["command has leading/trailing whitespace"],
            ),
            server(
                "local",
                "sentry",
                json!({"type": "sse", "url": "https://mcp.sentry.dev/sse"}),
                &[],
            ),
            server(
                "project",
                "widgets",
                json!({"command": "node", "args": ["widgets-server.js"], "alwaysLoad": true}),
                &[],
            ),
        ]);
        f.set_status(vec![
            json!({"name": "github", "status": "connected", "serverInfo": {"name": "github-mcp-server", "version": "0.6.0"}, "source": "user",
                   "tools": [
                       {"name": "create_issue", "description": "Create a new issue in a GitHub repository."},
                       {"name": "search_repositories", "description": "Search for GitHub repositories."},
                       {"name": "get_file_contents", "description": "Get the contents of a file or directory from a repository."}
                   ]}),
            json!({"name": "linear", "status": "needs-auth", "source": "project"}),
            json!({"name": "docs", "status": "failed", "error": "MCP error -32000: Connection closed", "source": "user"}),
            json!({"name": "postgres", "status": "pending", "source": "project"}),
            json!({"name": "sentry", "status": "disabled", "source": "local"}),
            json!({"name": "widgets", "status": "connected", "serverInfo": {"name": "widgets", "version": "1.2.0"}, "source": "project",
                   "tools": [
                       {"name": "render_dashboard", "description": "Renders an interactive dashboard widget.", "_meta": {"ui": {"resourceUri": "ui://widgets/dashboard", "visibility": ["app"]}}},
                       {"name": "list_widgets", "description": "Lists available widgets as plain text."}
                   ]}),
            json!({"name": "claudius_goal", "status": "connected", "source": "sdk", "scope": "dynamic",
                   "tools": [{"name": "report_goal_achieved", "description": "Report that the session goal is achieved."}]}),
        ]);
        f
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    /// `GET /api/sessions`'s body.
    pub fn set_sessions(&self, sessions: Value) {
        self.with(|s| s.sessions = sessions);
    }

    pub fn set_servers(&self, servers: Vec<ConfiguredServer>) {
        self.with(|s| s.servers = servers);
    }

    pub fn set_config_file_errors(&self, errors: Vec<McpConfigFileError>) {
        self.with(|s| s.config_file_errors = errors);
    }

    /// The live session's `mcpServerStatus()` list.
    pub fn set_status(&self, status: Vec<Value>) {
        self.with(|s| s.status = status);
    }

    /// `statusError` (the CLI's status call failed).
    pub fn set_status_error(&self, e: Option<&str>) {
        self.with(|s| s.status_error = e.map(str::to_owned));
    }

    /// The list read's error text (`HTTP 500`, …), or none.
    pub fn fail_list(&self, e: Option<&str>) {
        self.with(|s| s.list_error = e.map(str::to_owned));
    }

    pub fn fail_sessions(&self, e: Option<&str>) {
        self.with(|s| s.sessions_error = e.map(str::to_owned));
    }

    /// Whether a save answers ok (a failed one changes nothing).
    pub fn set_upsert_ok(&self, ok: bool) {
        self.with(|s| s.upsert_error = (!ok).then(|| "HTTP 500".into()));
    }

    /// The error text a save returns, or `None` for success.
    pub fn set_upsert_error(&self, e: Option<&str>) {
        self.with(|s| s.upsert_error = e.map(str::to_owned));
    }

    /// A remove's answer; by default ok when the scope has the server.
    pub fn set_remove_ok(&self, ok: Option<bool>) {
        self.with(|s| {
            s.remove_override = ok.map(|ok| if ok { Ok(()) } else { Err("HTTP 404".into()) });
        });
    }

    /// The error text a remove returns, or `None` for the default lookup.
    pub fn set_remove_error(&self, e: Option<&str>) {
        self.with(|s| s.remove_override = e.map(|msg| Err(msg.to_owned())));
    }

    /// What a sign-in answers: the page to open, none, or its error.
    pub fn set_sign_in(&self, reply: Result<Option<&str>, &str>) {
        let reply = reply.map(|u| u.map(str::to_owned));
        self.with(|s| s.sign_in = reply.map_err(str::to_owned));
    }

    /// What sending the address the browser ended on answers.
    pub fn set_finish_sign_in(&self, reply: Result<(), &str>) {
        self.with(|s| s.finish_sign_in = reply.map_err(str::to_owned));
    }

    pub fn set_reconnect_ok(&self, ok: bool) {
        self.with(|s| s.reconnect_error = (!ok).then(|| "HTTP 500".into()));
    }

    pub fn set_reconnect_error(&self, e: Option<&str>) {
        self.with(|s| s.reconnect_error = e.map(str::to_owned));
    }

    pub fn set_reconnect_error_for(&self, name: &str, e: Option<&str>) {
        self.with(|s| match e {
            Some(msg) => {
                s.reconnect_errors.insert(name.to_owned(), msg.to_owned());
            }
            None => {
                s.reconnect_errors.remove(name);
            }
        });
    }

    pub fn set_toggle_ok(&self, ok: bool) {
        self.with(|s| s.toggle_ok = ok);
    }

    /// Holds that kind of answer back until [`FixtureMcpData::release`].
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

    /// The servers as the fixture holds them now.
    pub fn servers(&self) -> Vec<ConfiguredServer> {
        self.with(|s| s.servers.clone())
    }

    /// A gate's wait, when that kind is held.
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

impl McpData for FixtureMcpData {
    fn sessions(&self) -> McpFuture<Value> {
        let gate = self.gate(Gate::Sessions);
        let me = self.clone();
        self.with(|s| s.calls.push(Call::Sessions));
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| match &s.sessions_error {
                Some(e) => Err(e.clone()),
                None => Ok(s.sessions.clone()),
            })
        }
        .boxed()
    }

    fn list(&self, cwd: &str, session: Option<&str>) -> McpFuture<McpList> {
        let gate = self.gate(Gate::List);
        let me = self.clone();
        let (cwd, session) = (cwd.to_owned(), session.map(str::to_owned));
        self.with(|s| {
            s.calls.push(Call::List {
                cwd: cwd.clone(),
                session: session.clone(),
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
                let live = session.as_deref().is_some_and(|id| {
                    s.sessions
                        .as_array()
                        .is_some_and(|a| a.iter().any(|x| x["id"] == id))
                });
                let has_status = live && s.status_error.is_none();
                Ok(McpList {
                    configured: s.servers.clone(),
                    config_file_errors: s.config_file_errors.clone(),
                    status: if has_status {
                        s.status.iter().map(LiveStatus::from_json).collect()
                    } else {
                        Vec::new()
                    },
                    has_status,
                    status_error: if live { s.status_error.clone() } else { None },
                })
            })
        }
        .boxed()
    }

    fn upsert(&self, scope: Scope, cwd: &str, name: &str, config: &Value) -> McpFuture<()> {
        let gate = self.gate(Gate::Upsert);
        let me = self.clone();
        let call = Call::Upsert {
            scope,
            cwd: cwd.to_owned(),
            name: name.to_owned(),
            config: config.clone(),
        };
        self.with(|s| s.calls.push(call));
        let (name, config) = (name.to_owned(), config.clone());
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| {
                if let Some(err) = &s.upsert_error {
                    return Err(err.clone());
                }
                let server = ConfiguredServer::new(scope.as_str(), name.clone(), config);
                match s
                    .servers
                    .iter_mut()
                    .find(|x| x.scope == scope.as_str() && x.name == name)
                {
                    Some(x) => *x = server,
                    None => s.servers.push(server),
                }
                Ok(())
            })
        }
        .boxed()
    }

    fn remove(&self, scope: &str, cwd: &str, name: &str) -> McpFuture<()> {
        let res = self.with(|s| {
            s.calls.push(Call::Remove {
                scope: scope.into(),
                cwd: cwd.into(),
                name: name.into(),
            });
            let at = s
                .servers
                .iter()
                .position(|x| x.scope == scope && x.name == name);
            let res = s.remove_override.clone().unwrap_or_else(|| {
                if at.is_some() {
                    Ok(())
                } else {
                    Err("HTTP 404".into())
                }
            });
            if res.is_ok()
                && let Some(i) = at
            {
                s.servers.remove(i);
            }
            res
        });
        async move { res }.boxed()
    }

    fn reconnect(&self, name: &str, session: &str) -> McpFuture<()> {
        let gate = self.gate(Gate::Reconnect);
        let me = self.clone();
        let name_owned = name.to_owned();
        let call = Call::Reconnect {
            name: name_owned.clone(),
            session: session.into(),
        };
        self.with(|s| s.calls.push(call));
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| {
                if let Some(err) = s.reconnect_errors.get(&name_owned) {
                    return Err(err.clone());
                }
                match &s.reconnect_error {
                    Some(err) => Err(err.clone()),
                    None => Ok(()),
                }
            })
        }
        .boxed()
    }

    fn sign_in(&self, name: &str, session: &str) -> McpFuture<Option<String>> {
        let reply = self.with(|s| {
            s.calls.push(Call::SignIn {
                name: name.into(),
                session: session.into(),
            });
            s.sign_in.clone()
        });
        async move { reply }.boxed()
    }

    fn finish_sign_in(&self, name: &str, session: &str, callback: &str) -> McpFuture<()> {
        let reply = self.with(|s| {
            s.calls.push(Call::FinishSignIn {
                name: name.into(),
                session: session.into(),
                callback: callback.into(),
            });
            s.finish_sign_in.clone()
        });
        async move { reply }.boxed()
    }

    fn toggle(&self, name: &str, session: &str, enabled: bool) -> BoxFuture<'static, bool> {
        let ok = self.with(|s| {
            s.calls.push(Call::Toggle {
                name: name.into(),
                session: session.into(),
                enabled,
            });
            if s.toggle_ok {
                for st in s.status.iter_mut().filter(|st| st["name"] == name) {
                    st["status"] = json!(if enabled { "connected" } else { "disabled" });
                }
            }
            s.toggle_ok
        });
        async move { ok }.boxed()
    }
}
