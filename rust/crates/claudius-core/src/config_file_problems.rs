//! `lib/server/config-file-problems.ts` (CC 2.1.327 + CC 2.1.328 + CC 2.1.340):
//! broken agent/skill frontmatter, `~/.claude/keybindings.json` errors, and
//! OpenTelemetry no-endpoint notices.
//!
//! Used by `GET /api/doctor/files` (and shareable with `GET /api/doctor`).

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::agents::{self, AgentScope};
use crate::keybindings;
use crate::skills::{self, SkillScope};
use crate::telemetry_env;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFileKind {
    Agent,
    Skill,
    Keybindings,
    Telemetry,
}

impl ConfigFileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ConfigFileKind::Agent => "agent",
            ConfigFileKind::Skill => "skill",
            ConfigFileKind::Keybindings => "keybindings",
            ConfigFileKind::Telemetry => "telemetry",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFileScope {
    User,
    Project,
}

impl ConfigFileScope {
    pub fn as_str(self) -> &'static str {
        match self {
            ConfigFileScope::User => "user",
            ConfigFileScope::Project => "project",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemWorkspace {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigFileProblem {
    pub kind: ConfigFileKind,
    pub scope: ConfigFileScope,
    pub name: String,
    pub path: String,
    pub reason: String,
    pub workspace: Option<ProblemWorkspace>,
}

impl ConfigFileProblem {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("kind".into(), json!(self.kind.as_str()));
        m.insert("scope".into(), json!(self.scope.as_str()));
        m.insert("name".into(), json!(self.name));
        m.insert("path".into(), json!(self.path));
        m.insert("reason".into(), json!(self.reason));
        if let Some(ws) = &self.workspace {
            m.insert("workspace".into(), json!({ "id": ws.id, "name": ws.name }));
        }
        Value::Object(m)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigFileWorkspace {
    pub id: String,
    pub name: String,
    pub root_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckLink {
    pub href: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigFileCheck {
    pub id: String,
    pub label: String,
    pub status: &'static str,
    pub detail: String,
    pub link: Option<CheckLink>,
    pub category: &'static str,
}

impl ConfigFileCheck {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), json!(self.id));
        m.insert("label".into(), json!(self.label));
        m.insert("status".into(), json!(self.status));
        m.insert("detail".into(), json!(self.detail));
        if let Some(link) = &self.link {
            m.insert(
                "link".into(),
                json!({ "href": link.href, "label": link.label }),
            );
        }
        m.insert("category".into(), json!(self.category));
        Value::Object(m)
    }
}

/// Agent and skill files in one scope whose frontmatter won't parse (or, for
/// project scope, exceeds 64 KB).
pub fn scope_file_problems(
    home: &str,
    scope: ConfigFileScope,
    project_cwd: &str,
    workspace: Option<ProblemWorkspace>,
) -> Vec<ConfigFileProblem> {
    let mut out = Vec::new();
    let problem_of = |raw: &str| {
        agents::frontmatter_error(raw).or_else(|| {
            if scope == ConfigFileScope::Project {
                agents::frontmatter_too_large(raw).map(str::to_owned)
            } else {
                None
            }
        })
    };

    let agent_scope = match scope {
        ConfigFileScope::User => AgentScope::User,
        ConfigFileScope::Project => AgentScope::Project,
    };
    if let Ok(agents) = agents::list_agents_in(home, agent_scope, project_cwd) {
        for a in agents {
            if let Some(reason) = problem_of(&a.raw) {
                out.push(ConfigFileProblem {
                    kind: ConfigFileKind::Agent,
                    scope,
                    name: a.name,
                    path: a.path,
                    reason,
                    workspace: workspace.clone(),
                });
            }
        }
    }

    let skill_scope = match scope {
        ConfigFileScope::User => SkillScope::User,
        ConfigFileScope::Project => SkillScope::Project,
    };
    if let Ok(skills) = skills::list_skills(home, skill_scope, project_cwd) {
        for s in skills {
            if let Some(reason) = problem_of(&s.raw) {
                out.push(ConfigFileProblem {
                    kind: ConfigFileKind::Skill,
                    scope,
                    name: s.name,
                    path: s.path,
                    reason,
                    workspace: workspace.clone(),
                });
            }
        }
    }

    out
}

/// `~/.claude/keybindings.json` problem, or `None` when it's fine or absent.
pub fn keybindings_problem(home: &str) -> Option<ConfigFileProblem> {
    match keybindings::read_keybindings(home) {
        Ok(val) => {
            if val.get("exists").and_then(Value::as_bool) != Some(true) {
                return None;
            }
            if !val.get("data").is_some_and(Value::is_object) {
                let path = val
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| keybindings::keybindings_path(home));
                return Some(ConfigFileProblem {
                    kind: ConfigFileKind::Keybindings,
                    scope: ConfigFileScope::User,
                    name: "keybindings.json".into(),
                    path,
                    reason: "Expected a JSON object".into(),
                    workspace: None,
                });
            }
            None
        }
        Err(e) => {
            let first = e.message.lines().next().unwrap_or("").trim();
            let reason = if first.is_empty() {
                "Unreadable file".to_owned()
            } else {
                first.to_owned()
            };
            Some(ConfigFileProblem {
                kind: ConfigFileKind::Keybindings,
                scope: ConfigFileScope::User,
                name: "keybindings.json".into(),
                path: keybindings::keybindings_path(home),
                reason,
                workspace: None,
            })
        }
    }
}

/// Every problem across the user scope, `keybindings.json`, optional
/// OpenTelemetry env, and the project scope of each given workspace. Deduped
/// by `path`.
pub fn list_config_file_problems(
    home: &str,
    workspaces: &[ConfigFileWorkspace],
    env: Option<&HashMap<String, String>>,
) -> Vec<ConfigFileProblem> {
    let mut all = Vec::new();
    if let Some(env) = env {
        for reason in telemetry_env::otel_endpoint_notices(env) {
            all.push(ConfigFileProblem {
                kind: ConfigFileKind::Telemetry,
                scope: ConfigFileScope::User,
                name: "OpenTelemetry".into(),
                path: "env:OpenTelemetry".into(),
                reason,
                workspace: None,
            });
        }
    }
    all.extend(scope_file_problems(home, ConfigFileScope::User, "", None));
    if let Some(kb) = keybindings_problem(home) {
        all.push(kb);
    }
    for ws in workspaces {
        all.extend(scope_file_problems(
            home,
            ConfigFileScope::Project,
            &ws.root_path,
            Some(ProblemWorkspace {
                id: ws.id.clone(),
                name: ws.name.clone(),
            }),
        ));
    }

    let mut seen = HashSet::new();
    all.retain(|p| seen.insert(p.path.clone()));
    all
}

fn problem_link(p: &ConfigFileProblem) -> CheckLink {
    match p.kind {
        ConfigFileKind::Keybindings => CheckLink {
            href: "/keybindings".into(),
            label: "Open Keybindings".into(),
        },
        ConfigFileKind::Telemetry => CheckLink {
            href: "/settings".into(),
            label: "Open Settings \u{2192} Environment".into(),
        },
        ConfigFileKind::Agent | ConfigFileKind::Skill => {
            let (page, label) = if p.kind == ConfigFileKind::Agent {
                ("agents", "Open Agents")
            } else {
                ("skills", "Open Skills")
            };
            let href = match &p.workspace {
                Some(ws) => format!("/{}/{page}", ws.id),
                None => format!("/{page}"),
            };
            CheckLink {
                href,
                label: label.into(),
            }
        }
    }
}

/// Doctor checks for a problem list: one `warn` per broken file, plus an `ok`
/// row for whichever of `"Agent and skill files"` / `"keybindings.json"` is
/// clean so the section never looks empty.
pub fn config_file_checks(problems: &[ConfigFileProblem]) -> Vec<ConfigFileCheck> {
    let mut checks: Vec<ConfigFileCheck> = problems
        .iter()
        .map(|p| {
            if p.kind == ConfigFileKind::Telemetry {
                return ConfigFileCheck {
                    id: "config-file:telemetry".into(),
                    label: "OpenTelemetry exporter has no endpoint".into(),
                    status: "warn",
                    detail: p.reason.clone(),
                    link: Some(problem_link(p)),
                    category: "config-files",
                };
            }
            let where_str = p.workspace.as_ref().map_or("user", |w| w.name.as_str());
            let what = match p.kind {
                ConfigFileKind::Agent => "Broken agent",
                ConfigFileKind::Skill => "Broken skill",
                ConfigFileKind::Keybindings => "Broken keybindings.json",
                ConfigFileKind::Telemetry => unreachable!(),
            };
            let ws_id = p.workspace.as_ref().map_or("user", |w| w.id.as_str());
            let label = if p.kind == ConfigFileKind::Keybindings {
                what.to_owned()
            } else {
                format!("{what} \u{2014} {} ({where_str})", p.name)
            };
            ConfigFileCheck {
                id: format!("config-file:{}:{ws_id}:{}", p.kind.as_str(), p.name),
                label,
                status: "warn",
                detail: format!("{} \u{2014} {}", p.path, p.reason),
                link: Some(problem_link(p)),
                category: "config-files",
            }
        })
        .collect();

    if !problems
        .iter()
        .any(|p| matches!(p.kind, ConfigFileKind::Agent | ConfigFileKind::Skill))
    {
        checks.push(ConfigFileCheck {
            id: "config-file:agents-skills".into(),
            label: "Agent and skill files".into(),
            status: "ok",
            detail: "No broken agent or skill files found.".into(),
            link: None,
            category: "config-files",
        });
    }
    if !problems
        .iter()
        .any(|p| p.kind == ConfigFileKind::Keybindings)
    {
        checks.push(ConfigFileCheck {
            id: "config-file:keybindings".into(),
            label: "keybindings.json".into(),
            status: "ok",
            detail: "No keybinding errors found.".into(),
            link: None,
            category: "config-files",
        });
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_home_produces_two_ok_checks() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_str().unwrap();
        let problems = list_config_file_problems(home, &[], None);
        assert!(problems.is_empty());
        let checks = config_file_checks(&problems);
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].id, "config-file:agents-skills");
        assert_eq!(checks[0].status, "ok");
        assert_eq!(checks[1].id, "config-file:keybindings");
        assert_eq!(checks[1].status, "ok");
    }

    #[test]
    fn detects_broken_agent_skill_keybindings_and_otel() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(home.join(".claude/agents")).unwrap();
        std::fs::create_dir_all(proj.join(".claude/skills/badskill")).unwrap();

        // User agent with unclosed frontmatter
        std::fs::write(
            home.join(".claude/agents/unclosed.md"),
            "---\nname: broken\nbody without closing",
        )
        .unwrap();
        // User agent with valid frontmatter (ignored)
        std::fs::write(
            home.join(".claude/agents/good.md"),
            "---\nname: good\ndescription: ok\n---\nbody\n",
        )
        .unwrap();
        // Project skill with non-mapping frontmatter
        std::fs::write(
            proj.join(".claude/skills/badskill/SKILL.md"),
            "---\n- a\n- b\n---\nbody\n",
        )
        .unwrap();
        // Non-object keybindings.json
        std::fs::write(home.join(".claude/keybindings.json"), "[1, 2, 3]").unwrap();

        let mut env = HashMap::new();
        env.insert("CLAUDE_CODE_ENABLE_TELEMETRY".into(), "1".into());
        env.insert("OTEL_METRICS_EXPORTER".into(), "otlp".into());

        let ws = ConfigFileWorkspace {
            id: "ws-1".into(),
            name: "My Proj".into(),
            root_path: proj.to_str().unwrap().to_owned(),
        };
        let problems = list_config_file_problems(home.to_str().unwrap(), &[ws], Some(&env));
        assert_eq!(problems.len(), 4);
        assert_eq!(problems[0].kind, ConfigFileKind::Telemetry);
        assert_eq!(problems[1].kind, ConfigFileKind::Agent);
        assert_eq!(problems[1].reason, "Frontmatter has no closing --- line");
        assert_eq!(problems[2].kind, ConfigFileKind::Keybindings);
        assert_eq!(problems[2].reason, "Expected a JSON object");
        assert_eq!(problems[3].kind, ConfigFileKind::Skill);
        assert_eq!(
            problems[3].reason,
            "Frontmatter is not a list of key: value fields"
        );
        assert_eq!(
            problems[3].workspace,
            Some(ProblemWorkspace {
                id: "ws-1".into(),
                name: "My Proj".into(),
            })
        );

        let checks = config_file_checks(&problems);
        assert_eq!(checks.len(), 4);
        assert!(checks.iter().all(|c| c.status == "warn"));
        assert_eq!(checks[3].link.as_ref().unwrap().href, "/ws-1/skills");
    }

    #[test]
    fn frontmatter_over_64kb_flagged_only_in_project_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(home.join(".claude/agents")).unwrap();
        std::fs::create_dir_all(proj.join(".claude/agents")).unwrap();

        let big = format!("---\ndescription: {}\n---\nbody\n", "a".repeat(65 * 1024));
        std::fs::write(home.join(".claude/agents/big.md"), &big).unwrap();
        std::fs::write(proj.join(".claude/agents/big.md"), &big).unwrap();

        let ws = ConfigFileWorkspace {
            id: "ws-big".into(),
            name: "Big".into(),
            root_path: proj.to_str().unwrap().to_owned(),
        };
        let problems = list_config_file_problems(home.to_str().unwrap(), &[ws], None);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].scope, ConfigFileScope::Project);
        assert!(problems[0].reason.contains("over 64 KB"));
    }

    #[test]
    fn dedupes_when_workspace_is_home() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_str().unwrap();
        std::fs::create_dir_all(tmp.path().join(".claude/agents")).unwrap();
        std::fs::write(tmp.path().join(".claude/agents/a.md"), "---\n[broken").unwrap();

        let ws = ConfigFileWorkspace {
            id: "ws-home".into(),
            name: "Home".into(),
            root_path: home.to_owned(),
        };
        let problems = list_config_file_problems(home, &[ws], None);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].scope, ConfigFileScope::User);
    }
}
