//! [`FixtureAgentsData`]: the page's data from memory, for the tests and
//! the screenshots. It keeps the agents of both scopes, the live sessions
//! and the SDK's answer, and every call; the list and the writes can be
//! made to fail, and the list, save and SDK answers held back (to see
//! "loading…" and "Loading SDK-reported agents…").

use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Value, json};

use crate::data::{AgentsData, LoadedReply, Reply};
use crate::types::{AgentFile, AgentScope, LoadedAgent, ScopeFiles};
use crate::view::RouteInfo;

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
/// The demo home.
pub const DEMO_HOME: &str = "/Users/demo";
/// The demo's live session in [`DEMO_CWD`].
pub const DEMO_SESSION: &str = "4f9c2a7e-1b3d-4c5e-8f6a-0d2e4b6c8a1f";

/// A request the page made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    List {
        cwd: String,
    },
    Put {
        scope: AgentScope,
        cwd: String,
        name: String,
        raw: String,
    },
    Delete {
        scope: AgentScope,
        cwd: String,
        name: String,
    },
    Sessions,
    SessionAgents {
        id: String,
    },
}

/// The answers that can be held back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    List,
    Put,
    Sessions,
    SessionAgents,
}

struct State {
    files: Vec<AgentFile>,
    list_error: Option<String>,
    /// A list error for one cwd only.
    list_error_in: Option<(String, String)>,
    put_reply: Option<Reply>,
    delete_reply: Option<Reply>,
    sessions: Result<Value, String>,
    session_agents: LoadedReply,
    held: Vec<(Gate, oneshot::Sender<()>)>,
    holding: Vec<Gate>,
    calls: Vec<Call>,
}

/// See the module docs. Clones share their state.
#[derive(Clone)]
pub struct FixtureAgentsData {
    state: Arc<Mutex<State>>,
}

impl Default for FixtureAgentsData {
    fn default() -> Self {
        Self::empty()
    }
}

/// An agent file from its front matter lines and body.
pub fn agent_md(front: &str, body: &str) -> String {
    format!("---\n{front}\n---\n\n{body}")
}

/// A listed agent.
pub fn agent(scope: AgentScope, name: &str, frontmatter: Value, raw: &str) -> AgentFile {
    let dir = match scope {
        AgentScope::User => format!("{DEMO_HOME}/.claude/agents"),
        AgentScope::Project => format!("{DEMO_CWD}/.claude/agents"),
    };
    AgentFile {
        scope,
        name: name.to_owned(),
        path: format!("{dir}/{name}.md"),
        frontmatter,
        body: raw.split("\n---\n").nth(1).unwrap_or_default().to_owned(),
        raw: raw.to_owned(),
    }
}

/// One of the SDK's loaded agents.
pub fn loaded(name: &str, model: Option<&str>, description: Option<&str>) -> LoadedAgent {
    LoadedAgent {
        name: name.to_owned(),
        model: model.map(str::to_owned),
        description: description.map(str::to_owned),
    }
}

impl FixtureAgentsData {
    /// No agents in either scope, no live session.
    pub fn empty() -> Self {
        FixtureAgentsData {
            state: Arc::new(Mutex::new(State {
                files: Vec::new(),
                list_error: None,
                list_error_in: None,
                put_reply: None,
                delete_reply: None,
                sessions: Ok(json!([])),
                session_agents: LoadedReply::Agents(Vec::new()),
                held: Vec::new(),
                holding: Vec::new(),
                calls: Vec::new(),
            })),
        }
    }

    /// Agents in both scopes (tools, more than five on one, every meta
    /// badge across them, one isolated in a worktree), and a live session
    /// in the demo workspace whose SDK reports the file agents plus the
    /// built-in ones.
    pub fn demo() -> Self {
        let f = Self::empty();
        let p = AgentScope::Project;
        let u = AgentScope::User;
        f.set_files(vec![
            agent(
                p,
                "code-reviewer",
                json!({"name": "code-reviewer", "description": "Independent code review on the current branch: reads the diff, surfaces correctness, performance and API-contract risks.", "tools": ["Read", "Grep", "Glob", "Bash"], "model": "claude-opus-4-7", "effort": "high", "maxTurns": 20}),
                &agent_md(
                    "name: code-reviewer\ndescription: Independent code review on the current branch: reads the diff, surfaces correctness, performance and API-contract risks.\ntools: [Read, Grep, Glob, Bash]\nmodel: claude-opus-4-7\neffort: high\nmaxTurns: 20",
                    "You review the diff on the current branch. Read every changed file in full,\nthen report correctness bugs first, risks second, style last.\n",
                ),
            ),
            agent(
                p,
                "migration-engineer",
                json!({"name": "migration-engineer", "description": "Plans and writes database migrations safely.", "tools": ["Read", "Edit", "Write", "Grep", "Glob", "Bash", "WebFetch"], "model": "claude-sonnet-4-5", "isolation": "worktree", "permissionMode": "acceptEdits", "skills": ["db-migration"], "autoCompactWindow": 120000}),
                &agent_md(
                    "name: migration-engineer\ndescription: Plans and writes database migrations safely.\ntools: [Read, Edit, Write, Grep, Glob, Bash, WebFetch]\nmodel: claude-sonnet-4-5\nisolation: worktree\npermissionMode: acceptEdits\nskills: [db-migration]\nautoCompactWindow: 120000",
                    "Read the current schema, draft the migration, and walk through the rollback path.\n",
                ),
            ),
            agent(
                p,
                "test-runner",
                json!({"name": "test-runner", "description": "Run the test suite and triage failures.", "background": true, "omitClaudeMd": true, "memory": "project", "experimental": {"cacheTtl": "1h"}, "mcpServers": {"playwright": {"command": "npx"}}}),
                &agent_md(
                    "name: test-runner\ndescription: Run the test suite and triage failures.\nbackground: true\nomitClaudeMd: true\nmemory: project\nexperimental:\n  cacheTtl: 1h\nmcpServers:\n  playwright:\n    command: npx",
                    "Run the suite, re-run the failures alone, and report the smallest reproducer.\n",
                ),
            ),
            agent(
                u,
                "docs-writer",
                json!({"name": "docs-writer", "description": "Drafts README and CHANGELOG updates from the actual code.", "tools": ["Read", "Edit", "Write"], "model": "claude-haiku-4-5"}),
                &agent_md(
                    "name: docs-writer\ndescription: Drafts README and CHANGELOG updates from the actual code.\ntools: [Read, Edit, Write]\nmodel: claude-haiku-4-5",
                    "Read the behaviour before writing about it. Never invent features.\n",
                ),
            ),
            agent(
                u,
                "explainer",
                json!({"name": "explainer", "description": "Explains a module in plain words."}),
                &agent_md(
                    "name: explainer\ndescription: Explains a module in plain words.",
                    "Explain what the module does, then how.\n",
                ),
            ),
        ]);
        f.set_sessions(Ok(json!([
            {"id": "a1b2c3d4-0000-4000-8000-000000000001", "cwd": "/Users/demo/src/other"},
            {"id": DEMO_SESSION, "cwd": DEMO_CWD},
        ])));
        f.set_session_agents(LoadedReply::Agents(vec![
            loaded(
                "general-purpose",
                None,
                Some("General-purpose agent for researching complex questions"),
            ),
            loaded(
                "Explore",
                Some("haiku"),
                Some("Fast agent for exploring codebases"),
            ),
            loaded(
                "code-reviewer",
                Some("claude-opus-4-7"),
                Some("Independent code review on the current branch"),
            ),
            loaded(
                "migration-engineer",
                Some("claude-sonnet-4-5"),
                Some("Plans and writes database migrations safely."),
            ),
            loaded(
                "test-runner",
                None,
                Some("Run the test suite and triage failures."),
            ),
        ]));
        f
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    pub fn set_files(&self, files: Vec<AgentFile>) {
        self.with(|s| s.files = files);
    }

    /// The agents as the fixture holds them now.
    pub fn files(&self) -> Vec<AgentFile> {
        self.with(|s| s.files.clone())
    }

    /// Makes the list answer this error (`None`: answer again).
    pub fn fail_list(&self, e: Option<&str>) {
        self.with(|s| s.list_error = e.map(str::to_owned));
    }

    /// Makes the list of `cwd` only answer this error.
    pub fn fail_list_in(&self, cwd: &str, e: &str) {
        self.with(|s| s.list_error_in = Some((cwd.to_owned(), e.to_owned())));
    }

    /// Makes every `PUT` answer this (`None`: write and answer ok).
    pub fn set_put_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.put_reply = reply);
    }

    /// Makes every `DELETE` answer this (`None`: remove and answer ok, or
    /// `not found`).
    pub fn set_delete_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.delete_reply = reply);
    }

    /// `GET /api/sessions`'s answer.
    pub fn set_sessions(&self, sessions: Result<Value, String>) {
        self.with(|s| s.sessions = sessions);
    }

    /// `GET /api/sessions/<id>/agents`'s answer.
    pub fn set_session_agents(&self, reply: LoadedReply) {
        self.with(|s| s.session_agents = reply);
    }

    /// Holds that kind of answer back until [`FixtureAgentsData::release`].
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

impl AgentsData for FixtureAgentsData {
    fn list(&self, cwd: &str) -> BoxFuture<'static, Result<Vec<ScopeFiles>, String>> {
        let gate = self.gate(Gate::List);
        let me = self.clone();
        let cwd = cwd.to_owned();
        self.with(|s| s.calls.push(Call::List { cwd: cwd.clone() }));
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| {
                if let Some(e) = &s.list_error {
                    return Err(e.clone());
                }
                if let Some((c, e)) = &s.list_error_in
                    && *c == cwd
                {
                    return Err(e.clone());
                }
                // The route: user then project, each sorted by name.
                Ok([AgentScope::User, AgentScope::Project]
                    .into_iter()
                    .map(|scope| {
                        let mut files: Vec<_> = s
                            .files
                            .iter()
                            .filter(|f| f.scope == scope)
                            .cloned()
                            .collect();
                        files.sort_by(|a, b| a.name.cmp(&b.name));
                        ScopeFiles { scope, files }
                    })
                    .collect())
            })
        }
        .boxed()
    }

    fn put(
        &self,
        scope: AgentScope,
        cwd: &str,
        name: &str,
        raw: &str,
    ) -> BoxFuture<'static, Reply> {
        let gate = self.gate(Gate::Put);
        let me = self.clone();
        self.with(|s| {
            s.calls.push(Call::Put {
                scope,
                cwd: cwd.to_owned(),
                name: name.to_owned(),
                raw: raw.to_owned(),
            })
        });
        let (name, raw) = (name.to_owned(), raw.to_owned());
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| {
                if let Some(r) = &s.put_reply {
                    return r.clone();
                }
                let fm = s
                    .files
                    .iter()
                    .find(|f| f.scope == scope && f.name == name)
                    .map(|f| f.frontmatter.clone())
                    .unwrap_or_else(|| json!({"name": name}));
                let file = agent(scope, &name, fm, &raw);
                match s
                    .files
                    .iter_mut()
                    .find(|f| f.scope == scope && f.name == name)
                {
                    Some(f) => *f = file,
                    None => s.files.push(file),
                }
                Reply::Ok
            })
        }
        .boxed()
    }

    fn delete(&self, scope: AgentScope, cwd: &str, name: &str) -> BoxFuture<'static, Reply> {
        let reply = self.with(|s| {
            s.calls.push(Call::Delete {
                scope,
                cwd: cwd.to_owned(),
                name: name.to_owned(),
            });
            if let Some(r) = &s.delete_reply {
                return r.clone();
            }
            let before = s.files.len();
            s.files.retain(|f| !(f.scope == scope && f.name == name));
            if s.files.len() == before {
                Reply::Failed {
                    status: 404,
                    error: Some(json!("not found")),
                }
            } else {
                Reply::Ok
            }
        });
        async move { reply }.boxed()
    }

    fn sessions(&self) -> BoxFuture<'static, Result<Value, String>> {
        let gate = self.gate(Gate::Sessions);
        let me = self.clone();
        self.with(|s| s.calls.push(Call::Sessions));
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| s.sessions.clone())
        }
        .boxed()
    }

    fn session_agents(&self, id: &str) -> BoxFuture<'static, LoadedReply> {
        let gate = self.gate(Gate::SessionAgents);
        let me = self.clone();
        self.with(|s| s.calls.push(Call::SessionAgents { id: id.to_owned() }));
        async move {
            if let Some(rx) = gate {
                let _ = rx.await;
            }
            me.with(|s| s.session_agents.clone())
        }
        .boxed()
    }
}
