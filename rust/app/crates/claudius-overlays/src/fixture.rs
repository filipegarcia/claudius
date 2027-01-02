//! [`FixtureOverlayData`]: the overlays' routes from memory (the demo app,
//! the view tests and the screenshots).

use std::collections::HashMap;
use std::sync::Mutex;

use claudius_git::changes::DiffMode;
use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value, json};

use crate::data::{FAILED_TO_FETCH, Fetched, OverlayData, OverlayRequest, Reply};
use crate::output_style::STATIC_OUTPUT_STYLES;

/// How the fixture answers the context route.
#[derive(Clone, Debug)]
pub enum ContextReply {
    Json(Value),
    Error(String),
    /// Never answers (the overlay stays loading).
    Pending,
}

#[derive(Clone, Debug)]
struct SlashAnswers {
    styles: Fetched,
    set_style: Option<Fetched>,
    worktrees: Fetched,
    usage_behaviors: Fetched,
    doctor_files: Fetched,
    session_models: Fetched,
    git_repos: Fetched,
    git_status: HashMap<Option<String>, Fetched>,
    git_diff: HashMap<(Option<String>, String), Fetched>,
}

struct SlashFx {
    answers: SlashAnswers,
    /// Every output-style / worktrees request, oldest first.
    requests: Vec<OverlayRequest>,
    /// Held replies (while `hold`), released by [`FixtureOverlayData::release`].
    held: Vec<(oneshot::Sender<Fetched>, Fetched)>,
    hold: bool,
    /// The style the demo's PATCH last set.
    current: Option<String>,
}

impl SlashFx {
    fn demo() -> Self {
        SlashFx {
            answers: SlashAnswers {
                styles: Ok(Reply::json_ok(&json!({
                    "current": "default",
                    "available": STATIC_OUTPUT_STYLES,
                    "source": "fallback",
                }))),
                set_style: None,
                worktrees: Ok(Reply::json_ok(&demo_worktrees())),
                usage_behaviors: Ok(Reply::json_ok(&json!({ "behaviors": null }))),
                doctor_files: Ok(Reply::json_ok(&json!({ "problems": [] }))),
                session_models: Ok(Reply::json_ok(&json!({ "models": [] }))),
                git_repos: Ok(Reply::json_ok(&json!({ "repos": [] }))),
                git_status: HashMap::new(),
                git_diff: HashMap::new(),
            },
            requests: Vec::new(),
            held: Vec::new(),
            hold: false,
            current: None,
        }
    }
}

pub struct FixtureOverlayData {
    context: Mutex<ContextReply>,
    overrides: Mutex<Map<String, Value>>,
    /// The POSTs it took: `(cwd, name, value)`.
    posts: Mutex<Vec<(String, String, String)>>,
    /// Why the next POST isn't saved.
    refusal: Mutex<Option<String>>,
    slash: Mutex<SlashFx>,
}

impl FixtureOverlayData {
    pub fn new(context: ContextReply) -> Self {
        FixtureOverlayData {
            context: Mutex::new(context),
            overrides: Mutex::new(Map::new()),
            posts: Mutex::new(Vec::new()),
            refusal: Mutex::new(None),
            slash: Mutex::new(SlashFx::demo()),
        }
    }

    /// The demo session's context, output styles and worktrees.
    pub fn demo() -> Self {
        let f = Self::new(ContextReply::Json(demo_context()));
        f.set_override("pdf", "off");
        f
    }

    pub fn set_context(&self, r: ContextReply) {
        *self.context.lock().unwrap() = r;
    }

    pub fn set_override(&self, name: &str, value: &str) {
        self.overrides
            .lock()
            .unwrap()
            .insert(name.into(), value.into());
    }

    /// The next toggle fails, for `why`.
    pub fn refuse_toggle(&self, why: &str) {
        *self.refusal.lock().unwrap() = Some(why.into());
    }

    pub fn posts(&self) -> Vec<(String, String, String)> {
        self.posts.lock().unwrap().clone()
    }

    /// What the output-styles GET answers.
    pub fn set_styles(&self, answer: Fetched) {
        self.slash.lock().unwrap().answers.styles = answer;
    }

    /// What the output-style PATCH answers (`None`: `{ok: true, outputStyle}`,
    /// and the GET's `current` follows it).
    pub fn set_style_answer(&self, answer: Option<Fetched>) {
        self.slash.lock().unwrap().answers.set_style = answer;
    }

    /// What the worktrees GET answers.
    pub fn set_worktrees(&self, answer: Fetched) {
        self.slash.lock().unwrap().answers.worktrees = answer;
    }

    /// What the usage-behaviors GET answers.
    pub fn set_usage_behaviors(&self, answer: Fetched) {
        self.slash.lock().unwrap().answers.usage_behaviors = answer;
    }

    /// What `GET /api/doctor/files` answers.
    pub fn set_doctor_files(&self, answer: Fetched) {
        self.slash.lock().unwrap().answers.doctor_files = answer;
    }

    /// What `GET /api/sessions/<id>/model` answers.
    pub fn set_session_models(&self, answer: Fetched) {
        self.slash.lock().unwrap().answers.session_models = answer;
    }

    /// What `GET /api/workspaces/<ws>/git/repos` answers.
    pub fn set_git_repos(&self, answer: Fetched) {
        self.slash.lock().unwrap().answers.git_repos = answer;
    }

    /// What `GET /api/workspaces/<ws>/git/status[?repo=<repo>]` answers.
    pub fn set_git_status(&self, repo: Option<&str>, answer: Fetched) {
        self.slash
            .lock()
            .unwrap()
            .answers
            .git_status
            .insert(repo.map(str::to_owned), answer);
    }

    /// What `GET /api/workspaces/<ws>/git/diff?path=<path>&...[&repo=<repo>]` answers.
    pub fn set_git_diff(&self, repo: Option<&str>, path: &str, answer: Fetched) {
        self.slash
            .lock()
            .unwrap()
            .answers
            .git_diff
            .insert((repo.map(str::to_owned), path.to_owned()), answer);
    }

    /// Holds every output-style / worktrees reply from now on until
    /// [`Self::release`].
    pub fn hold(&self, on: bool) {
        self.slash.lock().unwrap().hold = on;
    }

    /// Answers the held output-style / worktrees requests, oldest first; how
    /// many.
    pub fn release(&self) -> usize {
        let held = std::mem::take(&mut self.slash.lock().unwrap().held);
        let n = held.len();
        for (tx, reply) in held {
            let _ = tx.send(reply);
        }
        n
    }

    /// Every output-style / worktrees request so far, oldest first.
    pub fn requests(&self) -> Vec<OverlayRequest> {
        self.slash.lock().unwrap().requests.clone()
    }

    fn answer_slash(&self, req: OverlayRequest) -> BoxFuture<'static, Fetched> {
        let mut fx = self.slash.lock().unwrap();
        let reply = match &req {
            OverlayRequest::OutputStyles { .. } => {
                let current = fx.current.clone();
                match (&fx.answers.styles, current) {
                    // The demo's GET reads back what its PATCH set.
                    (Ok(r), Some(cur)) if r.ok() => match r.json() {
                        Ok(Value::Object(mut m)) => {
                            m.insert("current".into(), json!(cur));
                            Ok(Reply::json_ok(&Value::Object(m)))
                        }
                        _ => Ok(r.clone()),
                    },
                    (a, _) => a.clone(),
                }
            }
            OverlayRequest::SetOutputStyle { style, .. } => match &fx.answers.set_style {
                Some(a) => a.clone(),
                None => {
                    fx.current = Some(style.clone());
                    Ok(Reply::json_ok(&json!({"ok": true, "outputStyle": style})))
                }
            },
            OverlayRequest::Worktrees { .. } => fx.answers.worktrees.clone(),
            OverlayRequest::UsageBehaviors { .. } => fx.answers.usage_behaviors.clone(),
            OverlayRequest::DoctorFiles => fx.answers.doctor_files.clone(),
            OverlayRequest::SessionModels { .. } => fx.answers.session_models.clone(),
            OverlayRequest::GitRepos { .. } => fx.answers.git_repos.clone(),
            OverlayRequest::GitStatus { repo, .. } => fx
                .answers
                .git_status
                .get(repo)
                .cloned()
                .unwrap_or_else(|| Ok(Reply::json_ok(&json!({ "isRepo": false, "files": [] })))),
            OverlayRequest::GitDiff { repo, path, .. } => fx
                .answers
                .git_diff
                .get(&(repo.clone(), path.clone()))
                .cloned()
                .unwrap_or_else(|| Ok(Reply::json_ok(&json!({ "diff": "", "binary": false })))),
        };
        fx.requests.push(req);
        if fx.hold {
            let (tx, rx) = oneshot::channel();
            fx.held.push((tx, reply));
            return rx
                .map(|r| r.unwrap_or_else(|_| Err(FAILED_TO_FETCH.to_owned())))
                .boxed();
        }
        futures::future::ready(reply).boxed()
    }
}

impl OverlayData for FixtureOverlayData {
    fn context(&self, _session_id: &str) -> BoxFuture<'static, Result<Value, String>> {
        match self.context.lock().unwrap().clone() {
            ContextReply::Json(v) => futures::future::ready(Ok(v)).boxed(),
            ContextReply::Error(e) => futures::future::ready(Err(e)).boxed(),
            ContextReply::Pending => futures::future::pending().boxed(),
        }
    }

    fn skill_overrides(&self, _cwd: &str) -> BoxFuture<'static, Result<Option<Value>, String>> {
        let o = self.overrides.lock().unwrap().clone();
        futures::future::ready(Ok(Some(json!({ "skillOverrides": o })))).boxed()
    }

    fn set_skill_override(
        &self,
        cwd: &str,
        name: &str,
        value: &str,
    ) -> BoxFuture<'static, Result<Value, String>> {
        self.posts
            .lock()
            .unwrap()
            .push((cwd.into(), name.into(), value.into()));
        if let Some(why) = self.refusal.lock().unwrap().take() {
            return futures::future::ready(Err(why)).boxed();
        }
        let mut o = self.overrides.lock().unwrap();
        o.insert(name.into(), value.into());
        let reply = json!({ "ok": true, "skillOverrides": o.clone() });
        futures::future::ready(Ok(reply)).boxed()
    }

    fn output_styles(&self, session_id: &str) -> BoxFuture<'static, Fetched> {
        self.answer_slash(OverlayRequest::OutputStyles {
            session_id: session_id.to_owned(),
        })
    }

    fn set_output_style(&self, session_id: &str, style: &str) -> BoxFuture<'static, Fetched> {
        self.answer_slash(OverlayRequest::SetOutputStyle {
            session_id: session_id.to_owned(),
            style: style.to_owned(),
        })
    }

    fn worktrees(&self, cwd: &str) -> BoxFuture<'static, Fetched> {
        self.answer_slash(OverlayRequest::Worktrees {
            cwd: cwd.to_owned(),
        })
    }

    fn usage_behaviors(&self, session_id: &str) -> BoxFuture<'static, Fetched> {
        self.answer_slash(OverlayRequest::UsageBehaviors {
            session_id: session_id.to_owned(),
        })
    }

    fn doctor_files(&self) -> BoxFuture<'static, Fetched> {
        self.answer_slash(OverlayRequest::DoctorFiles)
    }

    fn session_models(&self, session_id: &str) -> BoxFuture<'static, Fetched> {
        self.answer_slash(OverlayRequest::SessionModels {
            session_id: session_id.to_owned(),
        })
    }

    fn git_repos(&self, ws: &str) -> BoxFuture<'static, Fetched> {
        self.answer_slash(OverlayRequest::GitRepos { ws: ws.to_owned() })
    }

    fn git_status(&self, ws: &str, repo: Option<&str>) -> BoxFuture<'static, Fetched> {
        self.answer_slash(OverlayRequest::GitStatus {
            ws: ws.to_owned(),
            repo: repo.map(str::to_owned),
        })
    }

    fn git_diff(
        &self,
        ws: &str,
        path: &str,
        mode: DiffMode,
        repo: Option<&str>,
    ) -> BoxFuture<'static, Fetched> {
        self.answer_slash(OverlayRequest::GitDiff {
            ws: ws.to_owned(),
            path: path.to_owned(),
            mode,
            repo: repo.map(str::to_owned),
        })
    }
}

/// The demo's repo (`/demo`, the fixture world's cwd) and its worktrees.
pub fn demo_worktrees() -> Value {
    json!({
        "cwd": "/demo",
        "worktrees": [
            {"path": "/demo", "head": "4f2c9e1a7b3d5c60e8f1a2b3c4d5e6f708192a3b", "branch": "main"},
            {"path": "/demo/.claude/worktrees/search-ui", "head": "9a8b7c6d5e4f30211234567890abcdef12345678", "branch": "feat/search-ui"},
            {"path": "/tmp/demo-bisect", "head": "0123456789abcdef0123456789abcdef01234567", "detached": true, "prunable": true},
            {"path": "/demo-release", "head": "fedcba9876543210fedcba9876543210fedcba98", "branch": "release/1.4", "locked": true}
        ]
    })
}

/// A full `/context` reply: every section, the free-space row, the
/// weekly signal, the agents' and skills' paths (their tooltips).
pub fn demo_context() -> Value {
    json!({
        "categories": [
            { "id": "system_prompt", "name": "System prompt", "tokens": 3120, "color": "promptBorder", "kind": "used" },
            { "id": "system_tools", "name": "System tools", "tokens": 14_800, "color": "inactive", "kind": "used" },
            { "id": "mcp_tools", "name": "MCP tools", "tokens": 6250, "color": "info", "kind": "used" },
            { "id": "skills", "name": "Skills", "tokens": 2400, "color": "warning", "kind": "used" },
            { "id": "messages", "name": "Messages", "tokens": 41_900, "color": "purple_FOR_SUBAGENTS_ONLY", "kind": "used" },
            { "id": "free_space", "name": "Free space", "tokens": 131_530, "color": "promptBorder", "kind": "free" }
        ],
        "totalTokens": 68_470,
        "maxTokens": 200_000,
        "rawMaxTokens": 200_000,
        "percentage": 34,
        "gridRows": [],
        "model": "claude-opus-4-5",
        "memoryFiles": [
            { "path": "/repo/CLAUDE.md", "type": "Project", "tokens": 1840 },
            { "path": "~/.claude/CLAUDE.md", "type": "User", "tokens": 412 }
        ],
        "mcpTools": [
            { "name": "search", "serverName": "linear", "tokens": 3100, "isLoaded": true },
            { "name": "create_issue", "serverName": "linear", "tokens": 3150, "isLoaded": false }
        ],
        "mcpInstructions": [
            { "serverName": "linear", "tokens": 220 },
            { "serverName": "github", "tokens": 960 }
        ],
        "agents": [
            { "agentType": "reviewer", "source": "projectSettings", "path": "/repo/.claude/agents/reviewer.md", "tokens": 310 },
            { "agentType": "planner", "source": "plugin", "pluginId": "tools@market", "path": "/Users/demo/.claude/plugins/tools/agents/planner.md", "tokens": 1205 }
        ],
        "deferredBuiltinTools": [
            { "name": "NotebookEdit", "tokens": 620, "isLoaded": false }
        ],
        "skills": {
            "totalSkills": 5,
            "includedSkills": 3,
            "tokens": 2400,
            "skillFrontmatter": [
                { "name": "pdf", "source": "userSettings", "tokens": 480, "path": "/Users/demo/.claude/skills/pdf/SKILL.md" },
                { "name": "release", "source": "projectSettings", "tokens": 1250, "path": "/repo/.claude/skills/release/SKILL.md" },
                { "name": "lint", "source": "plugin", "tokens": 670, "pluginName": "devtools", "pluginId": "devtools@market", "path": "/Users/demo/.claude/plugins/devtools/skills/lint/SKILL.md" }
            ]
        },
        "weeklyUsedSkills": ["Release"]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_logs_holds_and_reads_back_its_pick() {
        let fx = FixtureOverlayData::demo();
        fx.hold(true);
        let mut get = fx.output_styles("s1");
        assert!((&mut get).now_or_never().is_none(), "held");
        assert_eq!(fx.release(), 1);
        let first = get.now_or_never().unwrap().unwrap();
        assert_eq!(first.json().unwrap()["current"], json!("default"));
        fx.hold(false);
        let set = fx
            .set_output_style("s1", "Concise")
            .now_or_never()
            .unwrap()
            .unwrap();
        assert_eq!(
            set.json().unwrap(),
            json!({"ok": true, "outputStyle": "Concise"})
        );
        let again = fx.output_styles("s1").now_or_never().unwrap().unwrap();
        assert_eq!(again.json().unwrap()["current"], json!("Concise"));
        assert_eq!(fx.requests().len(), 3);
        let wt = fx.worktrees("/demo").now_or_never().unwrap().unwrap();
        assert_eq!(wt.json().unwrap(), demo_worktrees());
        // A set answer replaces the demo's.
        fx.set_style_answer(Some(Err(FAILED_TO_FETCH.into())));
        assert_eq!(
            fx.set_output_style("s1", "x").now_or_never().unwrap(),
            Err(FAILED_TO_FETCH.into())
        );
    }
}
