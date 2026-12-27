//! [`crate::world::world_with`] with extra variables in every fake CLI's
//! environment (here `FAKE_CLAUDE_SCRIPT`, to change what the fake CLI's
//! init reports). A copy kept apart from `support/world.rs`, whose own
//! `world_env` is still uncommitted work of the other loop (2026-12-06);
//! fold this into it once that lands. `#[path]`-included after `world`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use claudius_app::engine::{Backend, EngineOptions, SchedulerMode};
use claudius_app::live::TransportShellData;
use claudius_core::{paths, workspaces};
use serde_json::json;

use crate::world::World;

/// [`crate::world::world_with`], with `extra` added to every CLI's
/// environment. Once per process (the HOME and config overrides are
/// process-wide).
pub fn world_env(
    claude_bin: PathBuf,
    names: &[&str],
    config_in_home: bool,
    extra: &[(&str, &str)],
) -> World {
    let root = tempfile::Builder::new()
        .prefix("claudius-app-world-")
        .tempdir()
        .unwrap();
    let home = root.path().join("home");
    let config = if config_in_home {
        home.join(".claude")
    } else {
        root.path().join("config")
    };
    for d in [&home, &config] {
        std::fs::create_dir_all(d).unwrap();
    }
    assert!(paths::set_home_override(home), "one world per process");
    assert!(paths::set_config_dir_override(config));
    let mut made = Vec::new();
    for name in names {
        let dir = root
            .path()
            .join("projects")
            .join(name.to_lowercase().replace(' ', "-"));
        std::fs::create_dir_all(&dir).unwrap();
        let ws = workspaces::create(workspaces::NewWorkspace {
            name: (*name).into(),
            root_path: dir.canonicalize().unwrap().display().to_string(),
            icon: None,
            defaults: Some(
                json!({"permissionMode": "default"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        })
        .unwrap();
        let v = serde_json::to_value(&ws).unwrap();
        made.push(serde_json::from_value(v).unwrap());
    }
    let mut env = HashMap::new();
    env.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    env.insert(
        "FAKE_CLAUDE_CONTROL_LOG".to_owned(),
        root.path().join("control-log.jsonl").display().to_string(),
    );
    env.insert(
        "FAKE_CLAUDE_LOG".to_owned(),
        root.path().join("stdin-log.jsonl").display().to_string(),
    );
    for (k, v) in extra {
        env.insert((*k).to_owned(), (*v).to_owned());
    }
    let backend = Arc::new(
        Backend::in_process(EngineOptions {
            claude_bin: Some(claude_bin),
            env_override: Some(env),
            scheduler: SchedulerMode::Off,
            scheduler_retry: None,
            dev_routes: true,
        })
        .unwrap(),
    );
    let data = Arc::new(TransportShellData::new(backend.clone()));
    World {
        root,
        backend,
        data,
        workspaces: made,
    }
}

/// The variable that tells a test binary it is [`own_process`]'s child,
/// running the test it names.
const OWN_PROCESS: &str = "CLAUDIUS_TEST_OWN_PROCESS";

/// Runs `body` in a process of its own: this test binary again, with only
/// the test `name` (`--exact`). A world is one per process (the HOME and
/// config overrides are process-wide), so a test file with several world
/// tests (the flow ports, one per spec) runs each this way; each gets a
/// fresh world, and its CLIs end with its process. The child's output is
/// shown when it fails.
#[allow(dead_code)] // the flow tests only
pub fn own_process(name: &str, body: impl FnOnce()) {
    if std::env::var(OWN_PROCESS).as_deref() == Ok(name) {
        body();
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(OWN_PROCESS, name)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "{name}, in its own process, failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("1 passed"),
        "{name} didn't run in its process:\n{stdout}\n{stderr}"
    );
}
