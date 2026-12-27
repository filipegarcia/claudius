//! `lib/server/auto-memory-enabled.ts` (CC 2.1.354): whether the engine runs
//! auto memory for a project, the gate for the checks that read saved
//! memories (the `MEMORY.md` load-limit problem and the prompt audit's
//! `memory` sources). A project with auto memory off has nothing loaded, so
//! neither warns about it.
//!
//! `Err(Threw)` is where the TS throws: a project or user settings file that
//! holds a literal `null` makes `effectiveAutoMemory` read a property off
//! `null` (unless the local file settles it first). Both callers catch it
//! and skip the project, so a caller treats `Err` as "don't check".

use std::collections::HashMap;

use claudius_agent::js;
use serde_json::{Map, Value};

use crate::settings::{self, Scope};

/// The TS threw (a `TypeError` reading off a `null` settings file).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Threw;

/// A settings file as `readSettings` hands it over, or `{}` when it threw:
/// `None` for a file holding `null`.
fn read_or_empty(scope: Scope, project_cwd: &str) -> Option<Map<String, Value>> {
    settings::read_settings_js(scope, project_cwd).unwrap_or_else(|_| Some(Map::new()))
}

/// `isAutoMemoryEnabledFor(projectCwd, env)`: off when
/// `CLAUDE_CODE_DISABLE_AUTO_MEMORY` is truthy in the engine's env (1 /
/// true / yes / on, any case, trimmed), or when the settings files resolve
/// `autoMemoryEnabled` to `false` (local > project > user; absent ⇒ on; a
/// file that doesn't parse sets nothing). The workspace record's own
/// `autoMemoryEnabled` isn't consulted: no session forwards it.
pub fn is_auto_memory_enabled_for(
    project_cwd: &str,
    env: &HashMap<String, String>,
) -> Result<bool, Threw> {
    let disabled = env
        .get("CLAUDE_CODE_DISABLE_AUTO_MEMORY")
        .map(|v| js::trim(&v.to_lowercase()).to_owned())
        .unwrap_or_default();
    if ["1", "true", "yes", "on"].contains(&disabled.as_str()) {
        return Ok(false);
    }
    let user = read_or_empty(Scope::User, project_cwd);
    let project = read_or_empty(Scope::Project, project_cwd);
    let local = read_or_empty(Scope::Local, project_cwd);
    // `effectiveAutoMemory("local", scopes, local?.autoMemoryEnabled)`.
    let flag = |m: &Map<String, Value>| m.get("autoMemoryEnabled").and_then(Value::as_bool);
    if let Some(v) = local.as_ref().and_then(flag) {
        return Ok(v);
    }
    for lower in [project, user] {
        let Some(m) = lower else {
            return Err(Threw);
        };
        if let Some(v) = flag(&m) {
            return Ok(v);
        }
    }
    Ok(true)
}

/// `autoMemoryChecksApply(projectCwd, env)`: auto memory is on AND neither
/// the user nor the local scope moves it with `autoMemoryDirectory` (a
/// non-blank string). The engine ignores that key in the checked-in project
/// file, so a project value doesn't skip the checks. Claudius reads
/// memories from the default `~/.claude/projects/<cwd>/memory`; with a
/// custom directory the engine loads a different `MEMORY.md`, so the checks
/// are skipped rather than guessed.
pub fn auto_memory_checks_apply(
    project_cwd: &str,
    env: &HashMap<String, String>,
) -> Result<bool, Threw> {
    if !is_auto_memory_enabled_for(project_cwd, env)? {
        return Ok(false);
    }
    for scope in [Scope::User, Scope::Local] {
        // A read that throws, or a `null` file (`null.autoMemoryDirectory`
        // throws inside the same `try`), is skipped.
        let Ok(Some(m)) = settings::read_settings_js(scope, project_cwd) else {
            continue;
        };
        if let Some(Value::String(dir)) = m.get("autoMemoryDirectory")
            && !js::trim(dir).is_empty()
        {
            return Ok(false);
        }
    }
    Ok(true)
}
