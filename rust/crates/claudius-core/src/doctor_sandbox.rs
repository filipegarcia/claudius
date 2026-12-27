//! `lib/server/doctor-sandbox.ts` (CC 2.1.353, main's accd6bff + 193ab24a;
//! CC 2.1.354's `sandbox.filesystem.ask`): "Added `claude doctor` warnings
//! on macOS and Linux for Windows-style sandbox paths in your own settings,
//! and for a managed `sandbox.enabled: false` that turns off your own
//! sandbox setting". Both are `GET /api/doctor` rows, after the macOS ones.
//!
//! "Your own settings" are the files a person edits: user settings, plus
//! each project workspace's `.claude/settings.json` and
//! `.claude/settings.local.json`. Claudius adds its own source to the
//! managed-off row: the workspace settings page's sandbox toggle
//! (`defaults.sandboxEnabled`), which the session forwards as
//! `sandbox.enabled: true` and which a managed `false` overrides the same way.
//!
//! The managed value is `sandbox.enabled` of the resolved managed source
//! ([`managed_settings::resolve_managed_raw`], the SDK's `resolveSettings`
//! `managed` source).

use serde_json::{Map, Value, json};

use crate::managed_settings;
use crate::settings::{self, Scope};
use crate::workspaces;

/// `SandboxDoctorCheck`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxDoctorCheck {
    pub id: &'static str,
    pub label: &'static str,
    pub detail: String,
}

impl SandboxDoctorCheck {
    /// The row, in the TS key order (`status` is always `warn`).
    pub fn to_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("id".into(), json!(self.id));
        m.insert("label".into(), json!(self.label));
        m.insert("status".into(), json!("warn"));
        m.insert("detail".into(), json!(self.detail));
        m
    }
}

/// `OwnSettingsFile`: a settings file someone edits and what it holds;
/// `settings` is `None` for a file holding a literal `null`.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnSettingsFile {
    pub file: String,
    pub settings: Option<Value>,
}

/// `FS_STRING_LISTS`: the legacy string lists of `sandbox.filesystem`.
const FS_STRING_LISTS: [&str; 4] = ["allowWrite", "denyWrite", "allowRead", "denyRead"];
/// `FS_RULE_LISTS`: the rule lists (CC 2.1.354 added `ask`).
const FS_RULE_LISTS: [&str; 3] = ["allow", "ask", "deny"];

/// `WINDOWS_PATH`: `/^(?:[A-Za-z]:[\\/]|\\\\)/` — `C:\…`, `C:/…` or a UNC
/// `\\server\share` path.
fn is_windows_path(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/'))
        || s.starts_with("\\\\")
}

/// `asRecord(v)`: a plain object.
fn as_record(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v.and_then(Value::as_object)
}

/// `windowsStyleSandboxPaths(settings)`: every Windows-style path in a
/// settings object's `sandbox.filesystem` lists (string lists first, then
/// `allow`, `ask`, `deny`, whose entries are a string or `{path}` with a
/// string or a list of them).
pub fn windows_style_sandbox_paths(settings: Option<&Value>) -> Vec<String> {
    let Some(fs_rules) = as_record(
        as_record(as_record(settings).and_then(|s| s.get("sandbox")))
            .and_then(|s| s.get("filesystem")),
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut consider = |p: &Value| {
        if let Some(s) = p.as_str()
            && is_windows_path(s)
        {
            out.push(s.to_owned());
        }
    };
    for key in FS_STRING_LISTS {
        if let Some(Value::Array(list)) = fs_rules.get(key) {
            list.iter().for_each(&mut consider);
        }
    }
    for key in FS_RULE_LISTS {
        let Some(Value::Array(list)) = fs_rules.get(key) else {
            continue;
        };
        for entry in list {
            if entry.is_string() {
                consider(entry);
                continue;
            }
            match as_record(Some(entry)).and_then(|e| e.get("path")) {
                Some(Value::Array(paths)) => paths.iter().for_each(&mut consider),
                Some(path) => consider(path),
                None => {}
            }
        }
    }
    out
}

/// `windowsSandboxPathsCheck(files)`: the Windows-paths row, or `None` when
/// no own settings file has one.
pub fn windows_sandbox_paths_check(files: &[OwnSettingsFile]) -> Option<SandboxDoctorCheck> {
    let hits: Vec<String> = files
        .iter()
        .filter_map(|f| {
            let paths = windows_style_sandbox_paths(f.settings.as_ref());
            (!paths.is_empty()).then(|| format!("{} (in {})", paths.join(", "), f.file))
        })
        .collect();
    if hits.is_empty() {
        return None;
    }
    Some(SandboxDoctorCheck {
        id: "sandbox-windows-paths",
        label: "Sandbox paths",
        detail: format!(
            "Sandbox paths written for Windows name no folder on this computer: {}. Write them as paths on this computer, such as ~/project or /Users/you/project.",
            hits.join("; ")
        ),
    })
}

/// The TS threw: `f.settings.sandbox` on a file holding `null`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Threw;

/// `managedSandboxOffCheck(managedEnabled, files, sandboxWorkspaces)`: the
/// managed-off row when managed settings set `sandbox.enabled` to exactly
/// `false` while an own file sets it to `true`, or a workspace has its
/// sandbox toggle on.
pub fn managed_sandbox_off_check(
    managed_enabled: Option<&Value>,
    files: &[OwnSettingsFile],
    sandbox_workspaces: &[String],
) -> Result<Option<SandboxDoctorCheck>, Threw> {
    if managed_enabled != Some(&Value::Bool(false)) {
        return Ok(None);
    }
    let mut on: Vec<&str> = Vec::new();
    for f in files {
        let Some(settings) = &f.settings else {
            return Err(Threw);
        };
        let enabled = as_record(as_record(Some(settings)).and_then(|s| s.get("sandbox")))
            .and_then(|s| s.get("enabled"));
        if enabled == Some(&Value::Bool(true)) {
            on.push(&f.file);
        }
    }
    if on.is_empty() && sandbox_workspaces.is_empty() {
        return Ok(None);
    }
    let mut parts: Vec<String> = Vec::new();
    if !on.is_empty() {
        parts.push(format!("sandbox.enabled: true in {}", on.join(", ")));
    }
    if !sandbox_workspaces.is_empty() {
        let names: Vec<String> = sandbox_workspaces
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect();
        parts.push(format!(
            "the sandbox setting of workspace{} {}",
            if sandbox_workspaces.len() == 1 {
                ""
            } else {
                "s"
            },
            names.join(", ")
        ));
    }
    let stop: Vec<&str> = [
        (!on.is_empty()).then_some("removing sandbox.enabled from your own settings"),
        (!sandbox_workspaces.is_empty()).then_some("turning the sandbox off in workspace settings"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let stop = stop.join(" and ");
    // `stop.charAt(0).toUpperCase() + stop.slice(1)`: both start with ASCII.
    let mut chars = stop.chars();
    let stop = match chars.next() {
        Some(c) => format!("{}{}", c.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    };
    Ok(Some(SandboxDoctorCheck {
        id: "sandbox-managed-off",
        label: "Sandbox",
        detail: format!(
            "Managed settings turn the sandbox off, so {} {} no effect. Your admin can remove sandbox.enabled from managed settings, which leaves the choice to each person. {stop} stops this warning.",
            parts.join(" and "),
            if parts.len() > 1 { "have" } else { "has" }
        ),
    }))
}

/// `managedSandboxEnabled()`: `sandbox.enabled` of the managed source, if
/// it sets one.
fn managed_sandbox_enabled() -> Option<Value> {
    let managed = managed_settings::resolve_managed_raw()?;
    managed.get("sandbox")?.as_object()?.get("enabled").cloned()
}

/// `ownSandboxSources()`: user settings plus each project workspace's
/// project and local files (each file once), and the names of workspaces
/// whose own sandbox toggle is on. `Err` where `pathFor` throws (a
/// workspace root it refuses), which drops both rows.
fn own_sandbox_sources() -> Result<(Vec<OwnSettingsFile>, Vec<String>), Threw> {
    let mut out: Vec<OwnSettingsFile> = Vec::new();
    let mut sandbox_workspaces: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut add = |scope: Scope, cwd: &str| -> Result<(), Threw> {
        let file = settings::settings_path(scope, cwd)
            .map_err(|_| Threw)?
            .to_string_lossy()
            .into_owned();
        if seen.contains(&file) {
            return Ok(());
        }
        seen.push(file.clone());
        // Unreadable: the config-files checks report broken JSON separately.
        if let Ok((value, null)) = settings::read_settings_raw(scope, cwd) {
            out.push(OwnSettingsFile {
                file,
                settings: (!null).then_some(value),
            });
        }
        Ok(())
    };
    add(Scope::User, "")?;
    for ws in workspaces::list().unwrap_or_default() {
        if ws.default_value("sandboxEnabled") == Some(&Value::Bool(true)) {
            sandbox_workspaces.push(ws.name.clone());
        }
        let project = match ws.extra.get("kind") {
            None | Some(Value::Null) => true,
            Some(Value::String(k)) => k == "project",
            Some(_) => false,
        };
        if !project {
            continue;
        }
        add(Scope::Project, &ws.root_path)?;
        add(Scope::Local, &ws.root_path)?;
    }
    Ok((out, sandbox_workspaces))
}

/// `sandboxDoctorChecks(platform)`: both rows, macOS and Linux only (as in
/// Claude Code; none on `win32`). Never fails: anything the TS would throw
/// leaves both rows out.
pub fn sandbox_doctor_checks(platform: &str) -> Vec<SandboxDoctorCheck> {
    if platform == "win32" {
        return Vec::new();
    }
    let Ok((files, sandbox_workspaces)) = own_sandbox_sources() else {
        return Vec::new();
    };
    let managed = managed_sandbox_enabled();
    let Ok(off) = managed_sandbox_off_check(managed.as_ref(), &files, &sandbox_workspaces) else {
        return Vec::new();
    };
    [windows_sandbox_paths_check(&files), off]
        .into_iter()
        .flatten()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, settings: Value) -> OwnSettingsFile {
        OwnSettingsFile {
            file: path.into(),
            settings: Some(settings),
        }
    }

    /// tests/unit/cc-parity-2.1.353-doctor-sandbox.test.ts
    #[test]
    fn windows_paths_in_every_filesystem_list() {
        let settings = json!({"sandbox": {"filesystem": {
            "allowWrite": ["C:\\Users\\me\\proj", "/tmp/ok"],
            "denyRead": ["D:/secrets"],
            "allow": ["~/fine", {"path": "\\\\server\\share"}, {"path": ["E:\\a", "/b"]}],
            "deny": [{"path": "/etc", "access": "write"}],
        }}});
        assert_eq!(
            windows_style_sandbox_paths(Some(&settings)),
            [
                "C:\\Users\\me\\proj",
                "D:/secrets",
                "\\\\server\\share",
                "E:\\a"
            ]
        );
        for junk in [
            json!({"sandbox": {"filesystem": {"allowWrite": ["/a", "~/b", "./c"]}}}),
            json!({}),
            json!({"sandbox": false}),
            json!({"sandbox": {"filesystem": {"allow": [null, 3, {"path": 4}]}}}),
            json!("C:/x"),
        ] {
            assert!(
                windows_style_sandbox_paths(Some(&junk)).is_empty(),
                "{junk}"
            );
        }
        assert!(windows_style_sandbox_paths(None).is_empty());
    }

    /// tests/unit/cc-parity-2.1.354-sandbox-ask.test.ts
    #[test]
    fn ask_is_walked_between_allow_and_deny() {
        let settings = json!({"sandbox": {"filesystem": {
            "ask": ["C:\\Users\\me\\proj", "/tmp/fine", {"path": "D:/data"}, {"path": ["\\\\server\\share", "~/ok"]}],
        }}});
        assert_eq!(
            windows_style_sandbox_paths(Some(&settings)),
            ["C:\\Users\\me\\proj", "D:/data", "\\\\server\\share"]
        );
        let settings = json!({"sandbox": {"filesystem": {
            "deny": ["Z:/deny"], "ask": ["Y:/ask"], "allow": ["X:/allow"],
        }}});
        assert_eq!(
            windows_style_sandbox_paths(Some(&settings)),
            ["X:/allow", "Y:/ask", "Z:/deny"]
        );
    }

    #[test]
    fn windows_paths_row_names_each_path_and_its_file() {
        let check = windows_sandbox_paths_check(&[
            file(
                "/Users/me/.claude/settings.json",
                json!({"sandbox": {"filesystem": {"allowWrite": ["C:\\work"]}}}),
            ),
            file("/repo/.claude/settings.json", json!({})),
        ])
        .unwrap();
        assert_eq!(
            (check.id, check.label),
            ("sandbox-windows-paths", "Sandbox paths")
        );
        assert_eq!(
            check.detail,
            "Sandbox paths written for Windows name no folder on this computer: C:\\work (in /Users/me/.claude/settings.json). Write them as paths on this computer, such as ~/project or /Users/you/project."
        );
        assert_eq!(windows_sandbox_paths_check(&[file("/x", json!({}))]), None);
    }

    #[test]
    fn managed_off_row() {
        let files = [
            file(
                "/Users/me/.claude/settings.json",
                json!({"sandbox": {"enabled": true}}),
            ),
            file(
                "/repo/.claude/settings.local.json",
                json!({"sandbox": {"enabled": false}}),
            ),
        ];
        let f = json!(false);
        let check = managed_sandbox_off_check(Some(&f), &files, &[])
            .unwrap()
            .unwrap();
        assert_eq!((check.id, check.label), ("sandbox-managed-off", "Sandbox"));
        assert_eq!(
            check.detail,
            "Managed settings turn the sandbox off, so sandbox.enabled: true in /Users/me/.claude/settings.json has no effect. Your admin can remove sandbox.enabled from managed settings, which leaves the choice to each person. Removing sandbox.enabled from your own settings stops this warning."
        );
        let only = managed_sandbox_off_check(Some(&f), &files[1..], &["claudius".into()])
            .unwrap()
            .unwrap();
        assert_eq!(
            only.detail,
            "Managed settings turn the sandbox off, so the sandbox setting of workspace \"claudius\" has no effect. Your admin can remove sandbox.enabled from managed settings, which leaves the choice to each person. Turning the sandbox off in workspace settings stops this warning."
        );
        let both = managed_sandbox_off_check(Some(&f), &files, &["a".into(), "b".into()])
            .unwrap()
            .unwrap();
        assert!(both.detail.contains("sandbox.enabled: true in /Users/me/.claude/settings.json and the sandbox setting of workspaces \"a\", \"b\" have no effect."));
        assert!(both.detail.contains("Removing sandbox.enabled from your own settings and turning the sandbox off in workspace settings stops this warning."));
        assert_eq!(
            managed_sandbox_off_check(None, &[], &["claudius".into()]),
            Ok(None)
        );
        // Silent unless managed is exactly false and something is on.
        for managed in [None, Some(json!(true)), Some(json!("false"))] {
            assert_eq!(
                managed_sandbox_off_check(managed.as_ref(), &files, &[]),
                Ok(None)
            );
        }
        assert_eq!(
            managed_sandbox_off_check(Some(&f), &files[1..], &[]),
            Ok(None)
        );
        // `f.settings.sandbox` on a `null` file throws, dropping both rows.
        let null = OwnSettingsFile {
            file: "/n".into(),
            settings: None,
        };
        assert_eq!(
            managed_sandbox_off_check(Some(&f), std::slice::from_ref(&null), &[]),
            Err(Threw)
        );
        assert_eq!(managed_sandbox_off_check(None, &[null], &[]), Ok(None));
    }

    #[test]
    fn skipped_on_windows() {
        assert!(sandbox_doctor_checks("win32").is_empty());
    }
}
