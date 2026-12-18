//! [`FixtureSkillsData`]: the page's data from memory, for the tests and
//! the screenshots. It keeps the skills of both scopes and every call; the
//! list and the writes can be made to fail, and the list and save answers
//! held back (to see "loading…" and "Saving…").

use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Value, json};

use crate::data::{Reply, SkillsData};
use crate::types::{ScopeFiles, SkillFile, SkillScope};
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

/// A request the page made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    List {
        cwd: String,
    },
    Put {
        scope: SkillScope,
        cwd: String,
        name: String,
        raw: String,
    },
    Delete {
        scope: SkillScope,
        cwd: String,
        name: String,
    },
}

/// The answers that can be held back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    List,
    Put,
}

struct State {
    files: Vec<SkillFile>,
    list_error: Option<String>,
    /// A list error for one cwd only.
    list_error_in: Option<(String, String)>,
    put_reply: Option<Reply>,
    delete_reply: Option<Reply>,
    held: Vec<(Gate, oneshot::Sender<()>)>,
    holding: Vec<Gate>,
    calls: Vec<Call>,
}

/// See the module docs. Clones share their state.
#[derive(Clone)]
pub struct FixtureSkillsData {
    state: Arc<Mutex<State>>,
}

impl Default for FixtureSkillsData {
    fn default() -> Self {
        Self::empty()
    }
}

/// A `SKILL.md` from its front matter lines and body.
pub fn skill_md(front: &str, body: &str) -> String {
    format!("---\n{front}\n---\n\n{body}")
}

/// A listed skill.
pub fn skill(scope: SkillScope, name: &str, frontmatter: Value, raw: &str) -> SkillFile {
    let dir = match scope {
        SkillScope::User => format!("{DEMO_HOME}/.claude/skills"),
        SkillScope::Project => format!("{DEMO_CWD}/.claude/skills"),
    };
    SkillFile {
        scope,
        name: name.to_owned(),
        path: format!("{dir}/{name}/SKILL.md"),
        frontmatter,
        body: raw.split("\n---\n").nth(1).unwrap_or_default().to_owned(),
        raw: raw.to_owned(),
        not_offered: !claudius_core::skill_names::is_engine_offerable_name(name),
    }
}

impl FixtureSkillsData {
    /// No skills in either scope.
    pub fn empty() -> Self {
        FixtureSkillsData {
            state: Arc::new(Mutex::new(State {
                files: Vec::new(),
                list_error: None,
                list_error_in: None,
                put_reply: None,
                delete_reply: None,
                held: Vec::new(),
                holding: Vec::new(),
                calls: Vec::new(),
            })),
        }
    }

    /// Skills in both scopes: tools (more than five on one), a `SKILL.md`
    /// name that differs from its folder, one the engine ignores, and a
    /// folder the engine won't offer (a Hangul filler in its name).
    pub fn demo() -> Self {
        let f = Self::empty();
        let p = SkillScope::Project;
        let u = SkillScope::User;
        f.set_files(vec![
            skill(
                p,
                "release-notes",
                json!({"name": "release-notes", "description": "Draft release notes from the merged PRs since the last tag. Groups by area and links each PR.", "allowed-tools": ["Read", "Grep", "Bash"]}),
                &skill_md(
                    "name: release-notes\ndescription: Draft release notes from the merged PRs since the last tag. Groups by area and links each PR.\nallowed-tools:\n  - Read\n  - Grep\n  - Bash",
                    "# Release notes\n\n1. List the PRs merged since the last tag (`git log --merges`).\n2. Group them by area (UI, server, docs).\n3. Link each PR and credit its author.\n",
                ),
            ),
            skill(
                p,
                "db-migration",
                json!({"name": "schema-change", "description": "Author a new SQLite migration with the next free id.", "allowed-tools": ["Read", "Write", "Edit", "Glob", "Grep", "Bash", "WebFetch"]}),
                &skill_md(
                    "name: schema-change\ndescription: Author a new SQLite migration with the next free id.\nallowed-tools: [Read, Write, Edit, Glob, Grep, Bash, WebFetch]",
                    "# Schema change\n\nPick the next id under `lib/server/db-migrations/` and write the SQL.\n",
                ),
            ),
            skill(
                p,
                "deploy\u{3164}",
                json!({"name": "deploy", "description": "Ship the current branch to staging."}),
                &skill_md(
                    "name: deploy\ndescription: Ship the current branch to staging.",
                    "# Deploy\n",
                ),
            ),
            skill(
                p,
                "triage",
                json!({"name": " triage ", "description": "Label and route new issues."}),
                &skill_md(
                    "name: \" triage \"\ndescription: Label and route new issues.",
                    "# Triage\n",
                ),
            ),
            skill(
                u,
                "commit-draft",
                json!({"name": "commit-draft", "description": "Draft a conventional commit message from the staged diff.", "allowed-tools": ["Bash"]}),
                &skill_md(
                    "name: commit-draft\ndescription: Draft a conventional commit message from the staged diff.\nallowed-tools:\n  - Bash",
                    "# Commit draft\n\nRead `git diff --staged` and summarize the why.\n",
                ),
            ),
            skill(
                u,
                "pdf",
                json!({"name": "pdf", "description": "Read, fill and merge PDF files."}),
                &skill_md(
                    "name: pdf\ndescription: Read, fill and merge PDF files.",
                    "# PDF\n",
                ),
            ),
        ]);
        f
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    pub fn set_files(&self, files: Vec<SkillFile>) {
        self.with(|s| s.files = files);
    }

    /// The skills as the fixture holds them now.
    pub fn files(&self) -> Vec<SkillFile> {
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

    /// Holds that kind of answer back until [`FixtureSkillsData::release`].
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

impl SkillsData for FixtureSkillsData {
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
                Ok([SkillScope::User, SkillScope::Project]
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
        scope: SkillScope,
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
                let file = skill(scope, &name, fm, &raw);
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

    fn delete(&self, scope: SkillScope, cwd: &str, name: &str) -> BoxFuture<'static, Reply> {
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
                Reply::Failed("not found".into())
            } else {
                Reply::Ok
            }
        });
        async move { reply }.boxed()
    }
}
