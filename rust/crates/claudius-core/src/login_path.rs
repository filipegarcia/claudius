//! The PATH of the user's login shell (GF357). Not in the TS.
//!
//! What Finder, the Dock or launchd starts on macOS gets `/usr/bin:/bin:
//! /usr/sbin:/sbin`, without the folders the user's shell files add: no
//! Homebrew, nvm, bun or uv. Every program the process starts inherits that.
//! So a start with no more than that asks the shell once, before anything
//! else runs, and takes its PATH, nothing but the PATH. A start from a
//! terminal has the user's own and keeps it.
//!
//! An interactive shell can take seconds, so its answer is kept in
//! [`FILE`] and the next start takes it from there, while the shell's files
//! are the same and the folders are still there. [`refresh`] then asks again,
//! with nothing waiting for it, for the start after that.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{Value, json};

/// `0` keeps the PATH as it is, for the tests: none may run the user's shell.
pub const ENV: &str = "CLAUDIUS_LOGIN_PATH";

/// What launchd gives, in any order.
const SYSTEM: [&str; 4] = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"];

/// The start waits this long for the shell.
const LIMIT: Duration = Duration::from_secs(4);

/// A PATH is shorter. What a shell file prints may not be.
const MAX_OUTPUT: usize = 1 << 20;

const MARK: &str = "__claudius_path__";

static OUTCOME: OnceLock<String> = OnceLock::new();

/// The last answer, in Claudius's own folder.
const FILE: &str = "login-path.json";

/// What decides the PATH of the usual shells: a change asks the shell again.
/// The rest waits for [`refresh`].
const SHELL_FILES: [&str; 10] = [
    "/etc/paths",
    "/etc/paths.d",
    "/etc/profile",
    "/etc/bashrc",
    "/etc/zshenv",
    "/etc/zprofile",
    "/etc/zshrc",
    "/etc/zlogin",
    "/etc/csh.cshrc",
    "/etc/csh.login",
];
const HOME_SHELL_FILES: [&str; 18] = [
    ".zshenv",
    ".zprofile",
    ".zshrc",
    ".zlogin",
    ".bash_profile",
    ".bash_login",
    ".bashrc",
    ".profile",
    ".cshrc",
    ".tcshrc",
    ".login",
    ".config/fish/config.fish",
    ".config/fish/conf.d",
    ".config/fish/fish_variables",
    ".nvm/alias/default",
    ".nvm/versions/node",
    ".cargo/env",
    ".local/bin/env",
];

/// The start that took a kept answer.
struct Kept {
    shell: PathBuf,
    /// The PATH the process was started with.
    path: String,
}

static KEPT: OnceLock<Kept> = OnceLock::new();

/// What [`adopt`] did, for the log.
pub fn outcome() -> Option<&'static str> {
    OUTCOME.get().map(String::as_str)
}

/// Gives this process the PATH of the user's login shell, if it was started
/// without one.
///
/// # Safety
/// Sets an environment variable: no other thread may run yet.
pub unsafe fn adopt() {
    let now = std::env::var("PATH").unwrap_or_default();
    let off = std::env::var_os(ENV).is_some_and(|v| v == "0");
    if !cfg!(target_os = "macos") || off || !is_bare(&now) {
        return;
    }
    let home = crate::paths::home_dir();
    let file = crate::paths::claudius_root().join(FILE);
    let asked = login_shell().and_then(|shell| {
        if let Some(path) = kept(&file, &shell, &home, &now) {
            let path_now = now.clone();
            let _ = KEPT.set(Kept {
                shell,
                path: path_now,
            });
            return Ok((path, "as the login shell gave it last time"));
        }
        ask_and_keep(&file, &shell, &home, &now, LIMIT).map(|p| (p, "from the login shell"))
    });
    let (found, how) = match asked {
        Ok((path, how)) => (split(&path), how.to_owned()),
        Err(why) => (usual_folders(&home), format!("usual folders ({why})")),
    };
    let path = join(found, &now);
    let _ = OUTCOME.set(format!("PATH {how}: {path}"));
    // SAFETY: the caller's.
    unsafe { std::env::set_var("PATH", path) };
}

/// Asks the shell for the next start, if this one took a kept answer. This
/// process keeps its PATH: other threads run by now. Call it off the main
/// thread, once the start is done.
pub fn refresh() {
    if let Some(now) = KEPT.get() {
        let file = crate::paths::claudius_root().join(FILE);
        let _ = ask_and_keep(
            &file,
            &now.shell,
            &crate::paths::home_dir(),
            &now.path,
            LIMIT,
        );
    }
}

/// When and how long each of the shell's files is, and the folders of `path`
/// that are there.
fn state(home: &Path, path: &str) -> Value {
    let there = SHELL_FILES.iter().map(PathBuf::from);
    let files = there.chain(HOME_SHELL_FILES.iter().map(|f| home.join(f)));
    let stamp = |file: PathBuf| {
        let meta = file.metadata().ok()?;
        let at = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(json!([at.as_nanos().to_string(), meta.len()]))
    };
    let folders: Vec<String> = split(path)
        .into_iter()
        .filter(|dir| Path::new(dir).is_dir())
        .collect();
    json!({ "files": files.map(stamp).collect::<Vec<_>>(), "folders": folders })
}

/// The answer in `file`, if `shell` gave it to a start with the PATH `now`
/// and would give it again as far as can be told without running it.
fn kept(file: &Path, shell: &Path, home: &Path, now: &str) -> Option<String> {
    let all: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let path = all.get("path")?.as_str()?;
    let same = all.get("shell")?.as_str()? == shell.to_string_lossy()
        && all.get("startedWith")?.as_str()? == now
        && all.get("state")? == &state(home, path);
    (same && !split(path).is_empty()).then(|| path.to_owned())
}

/// [`ask`], and what it says is kept in `file` if its folder is there.
fn ask_and_keep(
    file: &Path,
    shell: &Path,
    home: &Path,
    now: &str,
    limit: Duration,
) -> Result<String, String> {
    // A file that changes while the shell runs asks again.
    let before = state(home, "");
    let path = ask(shell, home, now, limit)?;
    let mut state = state(home, &path);
    state["files"] = before["files"].clone();
    let all = json!({
        "shell": shell.to_string_lossy(),
        "startedWith": now,
        "path": path,
        "state": state,
    });
    if file.parent().is_some_and(Path::is_dir) {
        let to = file.to_string_lossy();
        let temp = crate::atomic_write::random_temp_path(&to);
        let saved = crate::node_fs::write_bytes(&temp, all.to_string().as_bytes(), 0o600)
            .and_then(|()| crate::node_fs::rename(&temp, &to));
        if saved.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
    }
    Ok(path)
}

/// Whether `path` is no more than the system's folders.
fn is_bare(path: &str) -> bool {
    split(path).iter().all(|dir| SYSTEM.contains(&dir.as_str()))
}

fn split(path: &str) -> Vec<String> {
    let dirs = path.split(':').filter(|d| d.starts_with('/'));
    dirs.map(str::to_owned).collect()
}

/// `first`, then what only `now` has; each folder once.
fn join(first: Vec<String>, now: &str) -> String {
    let mut seen = HashSet::new();
    let mut all = first;
    all.extend(split(now));
    all.extend(SYSTEM.map(str::to_owned));
    all.retain(|dir| seen.insert(dir.clone()));
    all.join(":")
}

fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_absolute()
        && path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// `$SHELL`, else the account's.
fn login_shell() -> Result<PathBuf, String> {
    let set = std::env::var_os("SHELL").map(PathBuf::from);
    if let Some(shell) = set.filter(|s| is_program(s)) {
        return Ok(shell);
    }
    // SAFETY: no other thread runs yet, and the entry is copied at once.
    let account = unsafe {
        let entry = libc::getpwuid(libc::getuid());
        (!entry.is_null() && !(*entry).pw_shell.is_null()).then(|| {
            let shell = std::ffi::CStr::from_ptr((*entry).pw_shell);
            PathBuf::from(shell.to_string_lossy().into_owned())
        })
    };
    let zsh = Some(PathBuf::from("/bin/zsh"));
    let mut tries = [account, zsh].into_iter().flatten();
    tries
        .find(|s| is_program(s))
        .ok_or("no login shell".to_owned())
}

/// The PATH that `shell` has as an interactive login shell, once its files
/// have run on the PATH `now`. They may print, fail or never come back.
fn ask(shell: &Path, home: &Path, now: &str, limit: Duration) -> Result<String, String> {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    let name = shell.file_name().unwrap_or_default().to_string_lossy();
    // csh takes `-l` only alone.
    let flags: &[&str] = match &*name {
        "csh" | "tcsh" => &["-i", "-c"],
        _ => &["-i", "-l", "-c"],
    };
    // Each shell has these, and `printenv` prints PATH with colons in fish too.
    let script = format!("/bin/echo {MARK}; /usr/bin/printenv PATH; /bin/echo {MARK}");
    let mut cmd = std::process::Command::new(shell);
    crate::host_env::keep_server_env(&mut cmd);
    cmd.args(flags)
        .arg(script)
        .current_dir(if home.is_dir() { home } else { Path::new("/") })
        .env("PATH", now)
        // No question and no second program from oh-my-zsh.
        .env("DISABLE_AUTO_UPDATE", "true")
        .env("ZSH_TMUX_AUTOSTART", "false")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    // A session of its own: an interactive shell wants the terminal, and what
    // it started can be ended with it.
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{}: {e}", shell.display()))?;
    let group = child.id() as libc::pid_t;
    let mut out = child.stdout.take().ok_or("no output")?;
    let end = Instant::now() + limit;
    let mut text = Vec::new();
    let found = loop {
        // Not until the end of the output: something left behind may hold it.
        if let Some(path) = between_marks(&text) {
            break Ok(path);
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || text.len() > MAX_OUTPUT {
            break Err("the login shell didn't answer".to_owned());
        }
        let mut poll = libc::pollfd {
            fd: out.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        if unsafe { libc::poll(&mut poll, 1, left.as_millis().max(1) as libc::c_int) } <= 0 {
            continue;
        }
        let mut buf = [0; 4096];
        match out.read(&mut buf) {
            Ok(0) => break Err("the login shell didn't say".to_owned()),
            Ok(n) => text.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => break Err(e.to_string()),
        }
    };
    // It is about to exit by itself; an agent its files started stays.
    let soon = Instant::now() + Duration::from_millis(200);
    while found.is_ok() && Instant::now() < soon {
        if let Ok(Some(_)) = child.try_wait() {
            return found;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // SAFETY: our child's group; the child isn't reaped yet.
    unsafe {
        libc::kill(-group, libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
    found
}

/// The PATH between the last two marks. Shell files may print before, and
/// the marks each stand on a line of their own.
fn between_marks(out: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(out);
    let (rest, _) = text.rsplit_once(&format!("{MARK}\n"))?;
    let (_, path) = rest.rsplit_once(&format!("{MARK}\n"))?;
    let path = path.lines().find(|l| l.starts_with('/'))?;
    (!path.contains('\0')).then(|| path.to_owned())
}

/// Where the usual installers put programs, as far as they are there.
fn usual_folders(home: &Path) -> Vec<String> {
    let mut all: Vec<PathBuf> = [
        ".local/bin",
        ".bun/bin",
        ".cargo/bin",
        ".volta/bin",
        ".deno/bin",
        ".asdf/shims",
        ".local/share/mise/shims",
        "Library/pnpm",
    ]
    .map(|dir| home.join(dir))
    .into();
    all.extend(nvm_node(home));
    all.extend(["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"].map(PathBuf::from));
    all.retain(|dir| dir.is_dir());
    let names = all.iter().map(|dir| dir.to_string_lossy().into_owned());
    names.filter(|dir| !dir.contains(':')).collect()
}

/// nvm's default Node, else its newest.
fn nvm_node(home: &Path) -> Option<PathBuf> {
    let nvm = home.join(".nvm");
    let alias = std::fs::read_to_string(nvm.join("alias/default")).unwrap_or_default();
    let alias = alias.trim().trim_start_matches('v').to_owned();
    let numbers = |name: &str| -> Option<Vec<u64>> {
        let parts = name.strip_prefix('v')?.split('.');
        parts.map(|n| n.parse().ok()).collect()
    };
    let installed = std::fs::read_dir(nvm.join("versions/node")).ok()?;
    let mut all: Vec<(bool, Vec<u64>, PathBuf)> = installed
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let version = name.strip_prefix('v')?;
            let is_default = !alias.is_empty()
                && (version == alias || version.starts_with(&format!("{alias}.")));
            Some((is_default, numbers(&name)?, e.path().join("bin")))
        })
        .collect();
    all.sort();
    all.pop().map(|(_, _, bin)| bin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A stand-in shell that runs `files`, then the command it is given.
    fn shell(dir: &Path, files: &str) -> PathBuf {
        let at = dir.join("fakesh");
        // The command is the last argument.
        let run = format!("#!/bin/sh\n{files}\nfor last; do :; done\neval \"$last\"\n");
        std::fs::write(&at, run).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
        at
    }

    fn answer(files: &str, limit: Duration) -> (Result<String, String>, Duration) {
        let dir = tempfile::tempdir().unwrap();
        let since = Instant::now();
        let got = ask(
            &shell(dir.path(), files),
            dir.path(),
            "/usr/bin:/bin",
            limit,
        );
        (got, since.elapsed())
    }

    #[test]
    fn the_shells_path_is_read() {
        let long = Duration::from_secs(20);
        for files in [
            "export PATH=/opt/mine/bin:/usr/bin",
            "echo 'Welcome!'; printf 'no newline '; echo; export PATH=/opt/mine/bin:/usr/bin",
            // Something that outlives it and keeps the output open.
            "export PATH=/opt/mine/bin:/usr/bin; /bin/sleep 30 &",
            "false; cd /nowhere 2>/dev/null; export PATH=/opt/mine/bin:/usr/bin",
        ] {
            let (got, took) = answer(files, long);
            assert_eq!(got.as_deref(), Ok("/opt/mine/bin:/usr/bin"), "{files}");
            assert!(took < Duration::from_secs(10), "{files}: {took:?}");
        }
    }

    #[test]
    fn a_shell_that_hangs_or_fails_is_left() {
        let (got, took) = answer("/bin/sleep 30", Duration::from_millis(300));
        assert!(got.is_err());
        assert!(took < Duration::from_secs(10), "{took:?}");
        assert!(answer("exit 1", Duration::from_secs(20)).0.is_err());
        let (got, _) = answer("exec /usr/bin/yes", Duration::from_secs(20));
        assert!(got.is_err(), "endless output");
    }

    /// GP04: a start doesn't wait for a shell that answered before.
    #[test]
    fn the_shell_isnt_run_again_for_the_same_answer() {
        let home = tempfile::tempdir().unwrap();
        let at = |name: &str| home.path().join(name);
        let (runs, tools, file) = (at("runs"), at("tools"), at(FILE));
        std::fs::create_dir(&tools).unwrap();
        let sh = shell(
            home.path(),
            &format!(
                "echo run >> {}\nexport PATH={}:$PATH",
                runs.display(),
                tools.display()
            ),
        );
        let long = Duration::from_secs(20);
        let bare = "/usr/bin:/bin";
        let ran = || std::fs::read_to_string(&runs).map_or(0, |t| t.lines().count());
        // As a start does it.
        let start = |now: &str| {
            kept(&file, &sh, home.path(), now)
                .map_or_else(|| ask_and_keep(&file, &sh, home.path(), now, long), Ok)
        };
        let want = Ok(format!("{}:{bare}", tools.display()));
        for _ in 0..3 {
            assert_eq!(start(bare), want);
        }
        assert_eq!(ran(), 1);
        // The next start's answer comes from the PATH this one began with.
        assert_eq!(
            ask_and_keep(&file, &sh, home.path(), bare, long),
            want,
            "asked again, nothing added up"
        );
        assert_eq!(start(bare), want);
        assert_eq!(ran(), 2);
        // Another start PATH, a changed shell file, a folder that is gone,
        // and a file that can't be read: each asks.
        assert!(start("/usr/bin").is_ok());
        assert_eq!(ran(), 3);
        assert!(start(bare).is_ok());
        assert_eq!(ran(), 4);
        std::fs::write(at(".zshrc"), "# new\n").unwrap();
        assert!(start(bare).is_ok());
        assert_eq!(ran(), 5);
        std::fs::remove_dir(&tools).unwrap();
        assert!(start(bare).is_ok());
        assert_eq!(ran(), 6);
        std::fs::write(&file, "{").unwrap();
        assert!(start(bare).is_ok());
        assert_eq!(ran(), 7);
        assert!(start(bare).is_ok());
        assert_eq!(ran(), 7);
        let mode = file.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn only_a_bare_path_is_replaced() {
        assert!(is_bare("/usr/bin:/bin:/usr/sbin:/sbin"));
        assert!(is_bare(""));
        assert!(!is_bare("/opt/homebrew/bin:/usr/bin:/bin"));
        let found = split("/a:relative::/usr/bin:/a");
        assert_eq!(
            join(found, "/usr/bin:/b"),
            "/a:/usr/bin:/b:/bin:/usr/sbin:/sbin"
        );
    }

    #[test]
    fn the_usual_folders_have_nvms_default_node() {
        let home = tempfile::tempdir().unwrap();
        let bin = |v: &str| home.path().join(format!(".nvm/versions/node/{v}/bin"));
        for v in ["v9.1.0", "v22.3.0", "v22.11.0", "v24.0.1"] {
            std::fs::create_dir_all(bin(v)).unwrap();
        }
        std::fs::create_dir_all(home.path().join(".bun/bin")).unwrap();
        assert_eq!(nvm_node(home.path()), Some(bin("v24.0.1")));
        std::fs::create_dir_all(home.path().join(".nvm/alias")).unwrap();
        std::fs::write(home.path().join(".nvm/alias/default"), "22\n").unwrap();
        let all = usual_folders(home.path());
        assert_eq!(all[0], home.path().join(".bun/bin").display().to_string());
        assert_eq!(all[1], bin("v22.11.0").display().to_string());
    }
}
