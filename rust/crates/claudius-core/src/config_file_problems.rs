//! `lib/server/config-file-problems.ts` (CC 2.1.327, 2.1.328, 2.1.340 and
//! 2.1.354): broken agent/skill frontmatter, `~/.claude/keybindings.json`
//! errors, OpenTelemetry no-endpoint notices, and a project's auto-memory
//! `MEMORY.md` over the engine's 200-line / 25KB load limit (`kind:
//! "memory"`, one per project workspace with auto memory on; /status shows
//! its text when it's the overlay's own project, and the chat's start-up
//! notice fetches it per workspace with `?workspaceId=…&kind=memory`).
//!
//! Used by `GET /api/doctor/files` and `GET /api/doctor`.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::agents::{self, AgentScope};
use crate::auto_memory;
use crate::auto_memory_enabled;
use crate::engine_env;
use crate::keybindings;
use crate::node_fs;
use crate::settings_check;
use crate::skills::{self, SkillScope};
use crate::telemetry_env;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFileKind {
    Agent,
    Skill,
    /// A command file whose limits don't count.
    Command,
    Keybindings,
    Telemetry,
    Memory,
    /// A settings file that Claude Code doesn't use.
    Settings,
}

impl ConfigFileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ConfigFileKind::Agent => "agent",
            ConfigFileKind::Skill => "skill",
            ConfigFileKind::Command => "command",
            ConfigFileKind::Keybindings => "keybindings",
            ConfigFileKind::Telemetry => "telemetry",
            ConfigFileKind::Memory => "memory",
            ConfigFileKind::Settings => "settings",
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
    /// `memory` only: the project root the `MEMORY.md` belongs to, so
    /// /status can match its own cwd.
    pub project_root: Option<String>,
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
        if let Some(root) = &self.project_root {
            m.insert("projectRoot".into(), json!(root));
        }
        Value::Object(m)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigFileWorkspace {
    pub id: String,
    pub name: String,
    pub root_path: String,
    /// `(ws.kind ?? "project") === "project"`: a project workspace (the
    /// store's default), the only kind with an auto-memory folder to check.
    pub project: bool,
}

impl ConfigFileWorkspace {
    /// A workspace store record.
    pub fn of(ws: &crate::workspaces::Workspace) -> ConfigFileWorkspace {
        ConfigFileWorkspace {
            id: ws.id.clone(),
            name: ws.name.clone(),
            root_path: ws.root_path.clone(),
            project: match ws.extra.get("kind") {
                None | Some(Value::Null) => true,
                Some(Value::String(k)) => k == "project",
                Some(_) => false,
            },
        }
    }
}

/// `memoryIndexProblem(ws, env)` (CC 2.1.354): the over-limit `MEMORY.md`
/// problem for one project workspace; `None` when it's within both limits,
/// absent or unreadable, when auto memory is off there (nothing is loaded),
/// or when anything on the way throws.
pub fn memory_index_problem(
    home: &str,
    ws: &ConfigFileWorkspace,
    env: &HashMap<String, String>,
) -> Option<ConfigFileProblem> {
    if !ws.project {
        return None;
    }
    if !auto_memory_enabled::auto_memory_checks_apply(&ws.root_path, env).ok()? {
        return None;
    }
    let status = auto_memory::memory_index_load_status(home, &ws.root_path).ok()??;
    let reason = auto_memory::memory_index_limit_reason(Some(&status))?;
    Some(ConfigFileProblem {
        kind: ConfigFileKind::Memory,
        scope: ConfigFileScope::Project,
        name: "MEMORY.md".into(),
        path: status.path,
        reason,
        workspace: Some(ProblemWorkspace {
            id: ws.id.clone(),
            name: ws.name.clone(),
        }),
        project_root: Some(ws.root_path.clone()),
    })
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
                    project_root: None,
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
            let reason = skills::lost_user_only(&s.raw).or_else(|| problem_of(&s.raw));
            if let Some(reason) = reason {
                out.push(ConfigFileProblem {
                    kind: ConfigFileKind::Skill,
                    scope,
                    name: s.name,
                    path: s.path,
                    reason,
                    workspace: workspace.clone(),
                    project_root: None,
                });
            }
        }
    }

    let root = match scope {
        ConfigFileScope::User => home,
        ConfigFileScope::Project => project_cwd,
    };
    for (name, path, raw) in command_files(root) {
        if let Some(reason) = skills::lost_user_only(&raw) {
            out.push(ConfigFileProblem {
                kind: ConfigFileKind::Command,
                scope,
                name,
                path,
                reason,
                workspace: workspace.clone(),
                project_root: None,
            });
        }
    }

    out
}

/// The command files under `<root>/.claude/commands`, its folders included:
/// each one's name, path and text.
fn command_files(root: &str) -> Vec<(String, String, String)> {
    const DEPTH: usize = 8;
    const MOST: usize = 2000;
    let mut out = Vec::new();
    let mut folders = vec![(crate::node_path::join(&[root, ".claude", "commands"]), 0)];
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if out.len() >= MOST {
                return out;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() && depth < DEPTH {
                folders.push((path.to_string_lossy().into_owned(), depth + 1));
                continue;
            }
            let md = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("md"));
            // A linked file counts; a pipe would never end.
            if !md || !std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
                continue;
            }
            if let Ok(bytes) = std::fs::read(&path) {
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                out.push((
                    format!("/{name}"),
                    path.to_string_lossy().into_owned(),
                    String::from_utf8_lossy(&bytes).into_owned(),
                ));
            }
        }
    }
    out.sort();
    out
}

/// `~/.claude/keybindings.json` problem, or `None` when it's fine or absent.
pub fn keybindings_problem(home: &str) -> Option<ConfigFileProblem> {
    match keybindings::read_keybindings(home) {
        Ok(val) => {
            if val.get("exists").and_then(Value::as_bool) != Some(true) {
                return None;
            }
            let data = val.get("data").unwrap_or(&Value::Null);
            let flat = keybindings::has_flat_entries(data);
            if flat || !data.is_object() {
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
                    // The web page's own format (GF266).
                    reason: if flat {
                        "Saved in an old format that Claude Code can't read: open Keybindings \
                         and save it again"
                            .into()
                    } else {
                        "Expected a JSON object".into()
                    },
                    workspace: None,
                    project_root: None,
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
                project_root: None,
            })
        }
    }
}

/// The settings files of one scope that Claude Code doesn't use
/// ([`settings_check::file_problem`]): the user's, or a workspace's shared
/// and local ones.
pub fn settings_problems(
    home: &str,
    workspace: Option<&ConfigFileWorkspace>,
) -> Vec<ConfigFileProblem> {
    let root = workspace.map_or(home, |w| w.root_path.as_str());
    let names: &[&str] = match workspace {
        None => &["settings.json"],
        Some(_) => &["settings.json", "settings.local.json"],
    };
    names
        .iter()
        .filter_map(|name| {
            let path = format!("{}/.claude/{name}", root.trim_end_matches('/'));
            let bytes = node_fs::read(&path).ok()?;
            let text = String::from_utf8_lossy(&bytes);
            // It reads as no settings at all (GF866).
            let reason = if text.trim_start_matches('\u{feff}').trim().is_empty() {
                "is empty, so no setting from it applies".to_owned()
            } else {
                settings_check::file_problem(&text)?
            };
            Some(ConfigFileProblem {
                kind: ConfigFileKind::Settings,
                scope: match workspace {
                    None => ConfigFileScope::User,
                    Some(_) => ConfigFileScope::Project,
                },
                name: (*name).into(),
                path,
                reason,
                workspace: workspace.map(|w| ProblemWorkspace {
                    id: w.id.clone(),
                    name: w.name.clone(),
                }),
                project_root: None,
            })
        })
        .collect()
}

/// Which problems [`list_config_file_problems`] collects: `only: "memory"`
/// (CC 2.1.354) is the over-limit `MEMORY.md` problems alone, not deduped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProblemSet {
    #[default]
    All,
    MemoryOnly,
}

/// Every problem across the user scope, `keybindings.json`, optional
/// OpenTelemetry env, and the project scope of each given workspace (its
/// agent and skill files, then its `MEMORY.md`). Deduped by `path`. The
/// memory checks read `env` (`engineEnv()` when there is none).
pub fn list_config_file_problems(
    home: &str,
    workspaces: &[ConfigFileWorkspace],
    env: Option<&HashMap<String, String>>,
    only: ProblemSet,
) -> Vec<ConfigFileProblem> {
    let mut all = Vec::new();
    let engine;
    let memory_env = match env {
        Some(env) => env,
        None => {
            engine = engine_env::engine_env();
            &engine
        }
    };
    if only == ProblemSet::MemoryOnly {
        return workspaces
            .iter()
            .filter_map(|ws| memory_index_problem(home, ws, memory_env))
            .collect();
    }
    if let Some(env) = env {
        for reason in telemetry_env::otel_endpoint_notices(env) {
            all.push(ConfigFileProblem {
                kind: ConfigFileKind::Telemetry,
                scope: ConfigFileScope::User,
                name: "OpenTelemetry".into(),
                path: "env:OpenTelemetry".into(),
                reason,
                workspace: None,
                project_root: None,
            });
        }
    }
    all.extend(settings_problems(home, None));
    all.extend(scope_file_problems(home, ConfigFileScope::User, "", None));
    if let Some(kb) = keybindings_problem(home) {
        all.push(kb);
    }
    for ws in workspaces {
        all.extend(settings_problems(home, Some(ws)));
        all.extend(scope_file_problems(
            home,
            ConfigFileScope::Project,
            &ws.root_path,
            Some(ProblemWorkspace {
                id: ws.id.clone(),
                name: ws.name.clone(),
            }),
        ));
        all.extend(memory_index_problem(home, ws, memory_env));
    }

    let mut seen = HashSet::new();
    all.retain(|p| seen.insert(p.path.clone()));
    // What Claude can run by itself comes first.
    all.sort_by_key(|p| !p.reason.starts_with(skills::CLAUDE_CAN_RUN));
    all
}

fn problem_link(p: &ConfigFileProblem) -> CheckLink {
    match p.kind {
        ConfigFileKind::Command => CheckLink {
            href: match &p.workspace {
                Some(ws) => format!("/{}/files", ws.id),
                None => "/files".into(),
            },
            label: "Open Files".into(),
        },
        ConfigFileKind::Keybindings => CheckLink {
            href: "/keybindings".into(),
            label: "Open Keybindings".into(),
        },
        ConfigFileKind::Telemetry => CheckLink {
            href: "/settings".into(),
            label: "Open Settings \u{2192} Environment".into(),
        },
        ConfigFileKind::Memory => CheckLink {
            href: match &p.workspace {
                Some(ws) => format!("/{}/memory", ws.id),
                None => "/memory".into(),
            },
            label: "Open Memory".into(),
        },
        ConfigFileKind::Settings => CheckLink {
            href: "/settings".into(),
            label: "Open Settings".into(),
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
            if p.kind == ConfigFileKind::Memory {
                // CC 2.1.354 — MEMORY.md over the engine's load limit.
                return ConfigFileCheck {
                    id: format!(
                        "config-file:memory:{}",
                        p.workspace.as_ref().map_or("user", |w| w.id.as_str())
                    ),
                    label: format!(
                        "MEMORY.md over its load limit \u{2014} {}",
                        p.workspace.as_ref().map_or("user", |w| w.name.as_str())
                    ),
                    status: "warn",
                    detail: format!("{} \u{2014} {}", p.path, p.reason),
                    link: Some(problem_link(p)),
                    category: "config-files",
                };
            }
            if p.kind == ConfigFileKind::Settings {
                let ws = p.workspace.as_ref();
                return ConfigFileCheck {
                    id: format!(
                        "config-file:settings:{}:{}",
                        ws.map_or("user", |w| w.id.as_str()),
                        p.name
                    ),
                    label: format!(
                        "Claude Code doesn't use {} ({})",
                        p.name,
                        ws.map_or("user", |w| w.name.as_str())
                    ),
                    status: "warn",
                    detail: format!(
                        "{} \u{2014} {}. None of its settings apply until that is fixed.",
                        p.path, p.reason
                    ),
                    link: Some(problem_link(p)),
                    category: "config-files",
                };
            }
            let where_str = p.workspace.as_ref().map_or("user", |w| w.name.as_str());
            let what = match p.kind {
                ConfigFileKind::Agent => "Broken agent",
                ConfigFileKind::Skill => "Broken skill",
                ConfigFileKind::Command => "Broken command",
                ConfigFileKind::Keybindings => "Broken keybindings.json",
                ConfigFileKind::Telemetry | ConfigFileKind::Memory | ConfigFileKind::Settings => {
                    unreachable!()
                }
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
                // No page shows the user's own commands.
                link: (p.kind != ConfigFileKind::Command || p.workspace.is_some())
                    .then(|| problem_link(p)),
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
        let problems = list_config_file_problems(home, &[], None, ProblemSet::All);
        assert!(problems.is_empty());
        let checks = config_file_checks(&problems);
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].id, "config-file:agents-skills");
        assert_eq!(checks[0].status, "ok");
        assert_eq!(checks[1].id, "config-file:keybindings");
        assert_eq!(checks[1].status, "ok");
    }

    #[test]
    fn a_settings_file_that_is_not_used_has_its_row() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, proj) = (tmp.path().join("home"), tmp.path().join("proj"));
        for dir in [&home, &proj] {
            std::fs::create_dir_all(dir.join(".claude")).unwrap();
        }
        let user = home.join(".claude/settings.json");
        std::fs::write(&user, r#"{"cleanupPeriodDays":-1}"#).unwrap();
        std::fs::write(proj.join(".claude/settings.json"), "\n").unwrap();
        std::fs::write(proj.join(".claude/settings.local.json"), "{").unwrap();
        let ws = ConfigFileWorkspace {
            id: "w1".into(),
            name: "W".into(),
            root_path: proj.display().to_string(),
            project: false,
        };
        let home = home.to_str().unwrap();
        let problems = list_config_file_problems(home, &[ws], None, ProblemSet::All);
        let checks = config_file_checks(&problems);
        let rows: Vec<_> = checks
            .iter()
            .filter(|c| c.status == "warn")
            .map(|c| (c.id.as_str(), c.label.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "config-file:settings:user:settings.json",
                    "Claude Code doesn't use settings.json (user)"
                ),
                (
                    "config-file:settings:w1:settings.json",
                    "Claude Code doesn't use settings.json (W)"
                ),
                (
                    "config-file:settings:w1:settings.local.json",
                    "Claude Code doesn't use settings.local.json (W)"
                ),
            ]
        );
        let first = checks.iter().find(|c| c.status == "warn").unwrap();
        assert!(
            first.detail.contains("cleanupPeriodDays must be"),
            "{}",
            first.detail
        );
        assert!(problems[1].reason.contains("is empty"));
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
            project: true,
        };
        let problems =
            list_config_file_problems(home.to_str().unwrap(), &[ws], Some(&env), ProblemSet::All);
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
            project: true,
        };
        let problems =
            list_config_file_problems(home.to_str().unwrap(), &[ws], None, ProblemSet::All);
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
            project: true,
        };
        let problems = list_config_file_problems(home, &[ws], None, ProblemSet::All);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].scope, ConfigFileScope::User);
    }

    #[test]
    fn a_lost_user_only_mark_is_the_first_row() {
        let home = tempfile::tempdir().unwrap();
        let claude = home.path().join(".claude");
        let write = |rel: &str, text: &str| {
            let path = claude.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let marked = |first: &str, rest: &str| {
            format!("{first}---\nname: x\ndisable-model-invocation: true\n{rest}---\nGo.\n")
        };
        write("agents/a.md", "---\n- x\n  y: [\n---\nx\n");
        write("skills/blank/SKILL.md", &marked("\n", ""));
        write("skills/broken/SKILL.md", &marked("", "- x\n  y: [\n"));
        write("skills/fine/SKILL.md", &marked("", ""));
        write("commands/ops/deploy.md", &marked("", "- x\n  y: [\n"));
        write("commands/fine.md", &marked("", ""));
        write("commands/other.md", "---\n- x\n  y: [\n---\nx\n");
        let home = home.path().to_str().unwrap();
        let env = HashMap::new();
        let found = list_config_file_problems(home, &[], Some(&env), ProblemSet::All);
        let names: Vec<&str> = found.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["blank", "broken", "/deploy", "a"]);
        for check in &config_file_checks(&found)[..3] {
            assert!(
                check.detail.contains(skills::CLAUDE_CAN_RUN),
                "{}",
                check.detail
            );
        }
    }
}
