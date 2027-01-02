//! Port of `lib/server/host-env.ts` (CC 2.1.331).
//!
//! Environment variables that describe how the Claudius server process itself
//! runs, and must never reach the commands, hooks and MCP servers Claude
//! starts (e.g. `ELECTRON_RUN_AS_NODE=1` from the desktop host).

use std::collections::HashMap;

pub const HOST_ONLY_ENV_KEYS: &[&str] = &[
    "ELECTRON_RUN_AS_NODE",
    "ELECTRON_NO_ASAR",
    "ELECTRON_NO_ATTACH_CONSOLE",
];

/// The names that only this server reads: [`claudius_agent::SERVER_ONLY_ENV`].
pub const SERVER_ONLY_ENV_KEYS: &[&str] = &claudius_agent::SERVER_ONLY_ENV;

fn host_keys() -> impl Iterator<Item = &'static str> {
    HOST_ONLY_ENV_KEYS
        .iter()
        .chain(SERVER_ONLY_ENV_KEYS)
        .copied()
}

/// [`SERVER_ONLY_ENV_KEYS`] taken out of a command that is about to start.
pub fn keep_server_env(cmd: &mut std::process::Command) {
    for key in SERVER_ONLY_ENV_KEYS {
        cmd.env_remove(key);
    }
}

/// Whether the variable `name` is about a Claude or cloud account or about
/// telemetry: nothing that git reads to list something.
fn is_account_env(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    let starts = ["ANTHROPIC_", "AWS_", "CLAUDE_", "OTEL_"];
    starts.iter().any(|p| name.starts_with(p))
}

/// This process's variables that git goes without where it only lists, as the
/// SDK's does (`ai`, 0.3.358).
pub fn account_env_keys() -> Vec<String> {
    std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| is_account_env(name))
        .collect()
}

/// Remove the host-only keys from `env` in place.
pub fn scrub_host_env_in_place(env: &mut HashMap<String, String>) {
    for key in host_keys() {
        env.remove(key);
    }
}

/// Strip the host-only keys from a spawned child command's inherited env.
pub fn scrub_command_env(cmd: &mut tokio::process::Command) {
    for key in host_keys() {
        cmd.env_remove(key);
    }
}

/// `program`, a bare name, as it is to be started in a folder that isn't the
/// person's own work alone: found in the absolute folders of this process's
/// PATH. With no other entry in PATH that is the name itself.
pub fn from_absolute_path(program: &str) -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    find_absolute(program, &path).unwrap_or_else(|| program.to_owned())
}

/// `None` when `path` has only absolute folders, or `program` isn't a name.
fn find_absolute(program: &str, path: &std::ffi::OsStr) -> Option<String> {
    let dirs: Vec<_> = std::env::split_paths(path).collect();
    if program.contains('/') || dirs.iter().all(|d| d.is_absolute()) {
        return None;
    }
    let runs = |p: &std::path::Path| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        p.is_file()
    };
    let mut absolute = dirs.iter().filter(|d| d.is_absolute());
    let found = absolute.find_map(|d| Some(d.join(program)).filter(|p| runs(p)));
    // Nothing is there, so the start fails as it does for a missing program.
    let none = || std::path::Path::new("/var/empty").join(program);
    Some(found.unwrap_or_else(none).to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_program_comes_from_an_absolute_folder() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let git = bin.join("git");
        std::fs::write(&git, "").unwrap();
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
        let find = |program: &str, path: String| find_absolute(program, path.as_ref());
        let bin = bin.to_str().unwrap();
        let git = git.to_str().map(str::to_owned);
        assert_eq!(find("git", format!("/no:{bin}")), None);
        assert_eq!(find("./git", format!("rel:{bin}")), None);
        for path in [
            format!("rel:{bin}"),
            format!("{bin}:"),
            format!(".:/no:{bin}"),
        ] {
            assert_eq!(find("git", path), git);
        }
        let missing = find("gh", format!("rel:{bin}")).unwrap();
        assert!(!std::path::Path::new(&missing).exists());
    }

    #[test]
    fn scrub_host_env_drops_the_host_only_keys() {
        let mut orig = HashMap::new();
        orig.insert("PATH".into(), "/usr/bin".into());
        orig.insert("ELECTRON_RUN_AS_NODE".into(), "1".into());
        orig.insert("ELECTRON_NO_ASAR".into(), "1".into());
        orig.insert("ELECTRON_NO_ATTACH_CONSOLE".into(), "1".into());
        orig.insert("CLAUDIUS_ELECTRON".into(), "1".into());
        for key in SERVER_ONLY_ENV_KEYS {
            orig.insert((*key).into(), "a-stand-in".into());
        }

        let mut scrubbed = orig.clone();
        scrub_host_env_in_place(&mut scrubbed);
        assert_eq!(scrubbed.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert_eq!(
            scrubbed.get("CLAUDIUS_ELECTRON").map(String::as_str),
            Some("1")
        );
        for key in host_keys() {
            assert!(!scrubbed.contains_key(key), "scrubbed still has {key}");
            assert!(orig.contains_key(key), "{key} isn't tested");
        }
    }
}
