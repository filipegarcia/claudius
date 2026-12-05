//! `lib/server/updater/root.ts`: where the running Claudius lives on disk,
//! and how it was started.

use claudius_agent::js;

use crate::{node_fs, node_path};

/// `installRoot()`: `$CLAUDIUS_INSTALL_ROOT` trimmed when it has anything
/// in it, else the server's cwd.
pub fn install_root() -> String {
    if let Some(v) = std::env::var_os("CLAUDIUS_INSTALL_ROOT") {
        let v = v.to_string_lossy().into_owned();
        let trimmed = js::trim(&v);
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    process_cwd()
}

/// `process.cwd()`.
pub fn process_cwd() -> String {
    std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `daemonPidFile()`.
pub fn daemon_pid_file() -> String {
    node_path::join(&[&install_root(), ".claudius", "claudius.pid"])
}

/// `daemonLogFile()`.
pub fn daemon_log_file() -> String {
    node_path::join(&[&install_root(), ".claudius", "logs", "claudius.log"])
}

/// `claudiusdPath()`.
pub fn claudiusd_path() -> String {
    node_path::join(&[&install_root(), "bin", "claudiusd"])
}

/// `daemonRunsRustFrontDoor(root, env)`: whether the daemon serves through
/// the Rust front door `claudiusd up` builds from this checkout, so an
/// update must rebuild it (`claudiusd build-rust`) before the restart. All
/// of: claudiusd's state file (`<root>/.claudius/claudiusd.state`, there
/// while a `make up` / `make run` daemon runs) says `BACKEND=rust`;
/// `CLAUDIUS_BACKEND` (`var`) is unset, empty or `rust`; and
/// `CLAUDIUS_RS_BIN`, a prebuilt binary that is never built, is unset or
/// empty — the env the restart's `up` inherits. Whether the binary is
/// stale, and where cargo is, is claudiusd's call.
///
/// The state file is read as claudiusd's `load_state` reads it: a regular
/// file (through a symlink), `KEY=VALUE` lines split at the first `=` (no
/// trimming), a trailing `=` dropped, the last `BACKEND` winning, and a
/// final line without a newline ignored.
pub fn daemon_runs_rust_front_door(root: &str, var: impl Fn(&str) -> Option<String>) -> bool {
    // `(env.CLAUDIUS_BACKEND || "rust") !== "rust"`, `if (env.CLAUDIUS_RS_BIN)`.
    let backend_env = var("CLAUDIUS_BACKEND").unwrap_or_default();
    if !backend_env.is_empty() && backend_env != "rust" {
        return false;
    }
    if var("CLAUDIUS_RS_BIN").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    let path = node_path::join(&[root, ".claudius", "claudiusd.state"]);
    // `statSync(...).isFile()`: follows symlinks.
    if !std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return false;
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.split('\n').collect();
    // The text after the last newline: `read` skips it.
    lines.pop();
    let mut backend = "";
    for line in lines {
        let (key, value) = line.split_once('=').unwrap_or((line, ""));
        if key != "BACKEND" {
            continue;
        }
        // bash drops one trailing `=` only when the value has no other, but
        // the one value that can then read `rust` is `rust=`.
        backend = value.strip_suffix('=').unwrap_or(value);
    }
    backend == "rust"
}

/// [`daemon_runs_rust_front_door`] over this process's env.
pub fn process_daemon_runs_rust_front_door(root: &str) -> bool {
    daemon_runs_rust_front_door(root, |k| {
        std::env::var_os(k).map(|v| v.to_string_lossy().into_owned())
    })
}

/// `runtimeMode()`: `"dev"` with no PID file (a dangling link counts as
/// none), `"daemon"` when it holds a finite `Number(…)` above zero
/// (whatever the pid), else `"unknown"` — a file that can't be read or
/// doesn't read as a positive number.
pub fn runtime_mode() -> &'static str {
    let pid_path = daemon_pid_file();
    // `existsSync`: follows symlinks.
    if std::fs::metadata(&pid_path).is_err() {
        return "dev";
    }
    match node_fs::read_to_string(&pid_path) {
        Ok(raw) => {
            let pid = js::to_number(js::trim(&raw));
            if !pid.is_finite() || pid <= 0.0 {
                "unknown"
            } else {
                "daemon"
            }
        }
        Err(_) => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
    }

    /// A root whose state file holds `text` (`None`: no file).
    fn root_with(text: Option<&[u8]>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".claudius")).unwrap();
        if let Some(t) = text {
            std::fs::write(dir.path().join(".claudius/claudiusd.state"), t).unwrap();
        }
        dir
    }

    fn runs(text: &[u8], vars: &[(&str, &str)]) -> bool {
        let dir = root_with(Some(text));
        daemon_runs_rust_front_door(dir.path().to_str().unwrap(), env(vars))
    }

    const STATE: &[u8] = b"MODE=up\nBACKEND=rust\nHOST=127.0.0.1\nPORT=3000\nRS_BIN=/x/rust/target/release/claudius\n";

    #[test]
    fn the_state_file_decides() {
        assert!(runs(STATE, &[]));
        assert!(!runs(b"MODE=up\nBACKEND=ts\nRS_BIN=-\n", &[]));
        let none = root_with(None);
        assert!(!daemon_runs_rust_front_door(
            none.path().to_str().unwrap(),
            env(&[])
        ));
        // A directory where the file goes: not a state.
        let dir = root_with(None);
        std::fs::create_dir(dir.path().join(".claudius/claudiusd.state")).unwrap();
        assert!(!daemon_runs_rust_front_door(
            dir.path().to_str().unwrap(),
            env(&[])
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_state_file_is_followed() {
        let dir = root_with(None);
        std::fs::write(dir.path().join("real"), STATE).unwrap();
        std::os::unix::fs::symlink(
            dir.path().join("real"),
            dir.path().join(".claudius/claudiusd.state"),
        )
        .unwrap();
        assert!(daemon_runs_rust_front_door(
            dir.path().to_str().unwrap(),
            env(&[])
        ));
    }

    /// A FIFO where the file goes is no state, and isn't read (with a
    /// writer, a read would get `BACKEND=rust` instead of blocking).
    #[cfg(unix)]
    #[test]
    fn a_fifo_is_not_read() {
        let dir = root_with(None);
        let fifo = dir.path().join(".claudius/claudiusd.state");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let mut writer = std::process::Command::new("/bin/sh")
            .args(["-c", "printf 'BACKEND=rust\\n' > \"$1\"", "x"])
            .arg(&fifo)
            .spawn()
            .unwrap();
        let runs = daemon_runs_rust_front_door(dir.path().to_str().unwrap(), env(&[]));
        let _ = writer.kill();
        let _ = writer.wait();
        assert!(!runs);
    }

    #[test]
    fn the_env_the_restart_inherits() {
        assert!(runs(STATE, &[("CLAUDIUS_BACKEND", "rust")]));
        assert!(runs(STATE, &[("CLAUDIUS_BACKEND", "")]));
        assert!(!runs(STATE, &[("CLAUDIUS_BACKEND", "ts")]));
        // claudiusd refuses anything else; nothing to build then.
        assert!(!runs(STATE, &[("CLAUDIUS_BACKEND", "Rust")]));
        assert!(!runs(STATE, &[("CLAUDIUS_BACKEND", " rust")]));
        assert!(!runs(STATE, &[("CLAUDIUS_RS_BIN", "/opt/claudius")]));
        assert!(runs(STATE, &[("CLAUDIUS_RS_BIN", "")]));
    }

    #[test]
    fn lines_read_like_bash_read() {
        // The last BACKEND wins.
        assert!(runs(b"BACKEND=ts\nBACKEND=rust\n", &[]));
        assert!(!runs(b"BACKEND=rust\nBACKEND=ts\n", &[]));
        assert!(!runs(b"BACKEND=rust\nBACKEND\n", &[]));
        assert!(!runs(b"BACKEND=rust\nBACKEND=\n", &[]));
        // A final line without a newline is never read.
        assert!(!runs(b"MODE=up\nBACKEND=rust", &[]));
        assert!(runs(b"BACKEND=rust\nMODE=up", &[]));
        // One trailing `=` and no other goes; anything else stays.
        assert!(runs(b"BACKEND=rust=\n", &[]));
        assert!(!runs(b"BACKEND=rust==\n", &[]));
        assert!(!runs(b"BACKEND=ru=st=\n", &[]));
        assert!(!runs(b"BACKEND==rust\n", &[]));
        // No trimming: whitespace and CR are part of the key or value.
        assert!(!runs(b"BACKEND=rust\r\n", &[]));
        assert!(!runs(b" BACKEND=rust\n", &[]));
        assert!(!runs(b"BACKEND=rust \n", &[]));
        assert!(!runs(b"backend=rust\n", &[]));
        // Bytes that aren't UTF-8 elsewhere don't matter.
        assert!(runs(b"HOST=\xff\nBACKEND=rust\n", &[]));
    }
}
