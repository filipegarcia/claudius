//! [`FixtureOverlayData`]: the overlays' routes from memory (the demo app,
//! the view tests and the screenshots).

use std::sync::Mutex;

use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value, json};

use crate::data::OverlayData;

/// How the fixture answers the context route.
#[derive(Clone, Debug)]
pub enum ContextReply {
    Json(Value),
    Error(String),
    /// Never answers (the overlay stays loading).
    Pending,
}

pub struct FixtureOverlayData {
    context: Mutex<ContextReply>,
    overrides: Mutex<Map<String, Value>>,
    /// The POSTs it took: `(cwd, name, value)`.
    posts: Mutex<Vec<(String, String, String)>>,
}

impl FixtureOverlayData {
    pub fn new(context: ContextReply) -> Self {
        FixtureOverlayData {
            context: Mutex::new(context),
            overrides: Mutex::new(Map::new()),
            posts: Mutex::new(Vec::new()),
        }
    }

    /// The demo session's context.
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

    pub fn posts(&self) -> Vec<(String, String, String)> {
        self.posts.lock().unwrap().clone()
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
    ) -> BoxFuture<'static, Option<Value>> {
        self.posts
            .lock()
            .unwrap()
            .push((cwd.into(), name.into(), value.into()));
        let mut o = self.overrides.lock().unwrap();
        o.insert(name.into(), value.into());
        let reply = json!({ "ok": true, "skillOverrides": o.clone() });
        futures::future::ready(Some(reply)).boxed()
    }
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
