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

/// A copy of `env` without the host-only keys. Never mutates `env`.
pub fn scrub_host_env(env: &HashMap<String, String>) -> HashMap<String, String> {
    let mut out = env.clone();
    scrub_host_env_in_place(&mut out);
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_host_env_drops_electron_keys_without_mutating_input() {
        let mut orig = HashMap::new();
        orig.insert("PATH".into(), "/usr/bin".into());
        orig.insert("ELECTRON_RUN_AS_NODE".into(), "1".into());
        orig.insert("ELECTRON_NO_ASAR".into(), "1".into());
        orig.insert("ELECTRON_NO_ATTACH_CONSOLE".into(), "1".into());
        orig.insert("CLAUDIUS_ELECTRON".into(), "1".into());
        for key in SERVER_ONLY_ENV_KEYS {
            orig.insert((*key).into(), "a-stand-in".into());
        }

        let scrubbed = scrub_host_env(&orig);
        assert_eq!(scrubbed.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert_eq!(
            scrubbed.get("CLAUDIUS_ELECTRON").map(String::as_str),
            Some("1")
        );
        for key in host_keys() {
            assert!(!scrubbed.contains_key(key), "scrubbed still has {key}");
            assert!(orig.contains_key(key), "orig was mutated for {key}");
        }
    }
}
