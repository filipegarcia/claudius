//! The apply step (U19e): updater.ts's `applyCustomStaged` (L1015-1065),
//! which swaps a [`Staged`] bundle in for the running one, and
//! `openAppManagementSettings` (L577-603), the banner's way to the
//! permission that most often blocks that swap.
//!
//! [`apply`] writes the swap script ([`SwapScript`], `buildSwapScript`) to
//! `<staging>/claudius-swap.sh`, records the pending-update marker (so the
//! next launch can tell whether the swap took, [`crate::markers`]), and
//! starts `/bin/bash <script>` detached in a session of its own. Then it
//! returns: **quitting is the caller's** (the TS quits [`QUIT_DELAY`]
//! later, so the script is already waiting for the pid when it does). The
//! script waits for the app's pid to go, copies the new bundle next to the
//! old one, swaps it in and reopens the app, appending everything to
//! `<marker dir>/self-replace.log`.
//!
//! **Nothing here launches or quits anything by itself.** The relaunch
//! command (the script's `open`) and the App Management link's `open` are
//! parameters: the app passes [`OPEN_BIN`] ([`ApplyOptions::app`]); every
//! test passes a stand-in (`tests/no_real_open.rs` holds them to it). The
//! script only probes the pid it is given (`kill -0`), never signals it.
//!
//! **Deliberate differences from the TS:**
//!
//! - The script's name is fixed (`claudius-swap.sh`, not
//!   `claudius-swap-<label>.sh`) and it lives in the staging directory
//!   (Electron's temp); a file or symlink already there is removed first,
//!   and the new one is created, never written through.
//! - A staged bundle that is no longer there (or not inside the staging
//!   directory) is `manual-download` before anything is written or started
//!   (the TS would quit into a swap whose `ditto` fails, then report the
//!   App Management block on the relaunch).
//! - Bundles earlier stages left in the staging directory are cleared
//!   ([`crate::markers::clear_staged_bundles`]), keeping the one swapped in.
//! - When the script can't be started, the marker just written is deleted
//!   again (the TS keeps it, and the next launch would blame App
//!   Management for a swap that never ran).

use std::io::Write as _;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use claudius_core::node_fs::{self, FsError};
use claudius_core::node_path;

use crate::mac::{OPEN_BIN, SwapScript, swap_failure_path};
use crate::markers::{
    PENDING_UPDATE_FILE, PendingTarget, SELF_REPLACE_LOG, bundle_ino, clear_staged_bundles,
    persist_pending_update,
};
use crate::stage::{Staged, manual_download, run_tool};
use crate::status::UpdaterStatus;
use crate::updater::{PendingUpdate, classify_updater_error};

/// The shell the swap script runs in (L1057).
pub const BASH_BIN: &str = "/bin/bash";

/// The swap script's file, in the staging directory.
pub const SWAP_SCRIPT_FILE: &str = "claudius-swap.sh";

/// How long the TS waits after starting the script before it quits
/// (L1060-1061): the script is in its wait loop by then.
pub const QUIT_DELAY: Duration = Duration::from_millis(250);

/// System Settings, Privacy & Security, App Management (macOS 13+, L589-591).
pub const APP_MANAGEMENT_URL: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AppManagement";

/// Privacy & Security's root, the fallback when the anchor doesn't open
/// (L592-598).
pub const PRIVACY_SECURITY_URL: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension";

/// How long one `open` of a settings link may take.
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

/// What [`apply`] works with besides the staged bundle.
#[derive(Clone, Copy, Debug)]
pub struct ApplyOptions<'a> {
    /// The marker directory ([`crate::markers::marker_dir`]): the
    /// pending-update marker and the script's log go there.
    pub marker_dir: &'a str,
    /// The running bundle the new one replaces (`app_bundle_from_exec_path`
    /// of the executable), `None` outside a bundle.
    pub running_bundle: Option<&'a str>,
    /// The pid the script waits for: the app's own (`process.pid`).
    pub pid: u32,
    /// The script's relaunch command, [`OPEN_BIN`] in the app. Tests pass
    /// `/usr/bin/true` or a recorder: never the default.
    pub open_bin: &'a str,
    /// The shell the script runs in, [`BASH_BIN`].
    pub bash: &'a str,
    /// `process.platform`'s name, for the error classification.
    pub platform: &'a str,
    /// `Date.now()`, the marker's `attemptedAt`.
    pub now: f64,
}

impl<'a> ApplyOptions<'a> {
    /// The running app's options: its own pid, `/usr/bin/open`, `/bin/bash`,
    /// this OS, the time now. Only the app (U19f) builds these; a test that
    /// did would relaunch a real app.
    pub fn app(marker_dir: &'a str, running_bundle: Option<&'a str>) -> Self {
        ApplyOptions {
            marker_dir,
            running_bundle,
            pid: std::process::id(),
            open_bin: OPEN_BIN,
            bash: BASH_BIN,
            platform: crate::node_platform(),
            now: claudius_core::now_ms() as f64,
        }
    }
}

/// A swap under way: the script runs, and the caller quits.
#[derive(Debug)]
pub struct Applied {
    /// The detached `/bin/bash` running the script. Dropping it neither
    /// waits for nor stops it; once the app quits, launchd reaps it.
    pub child: Child,
    /// `<staging>/claudius-swap.sh`.
    pub script_path: String,
    /// `<marker dir>/self-replace.log`.
    pub log_path: String,
    /// The marker written, or why it couldn't be (the TS only logs that,
    /// L443-445; the swap goes ahead).
    pub pending: Result<PendingUpdate, String>,
    /// Bundles earlier stages left, removed.
    pub cleared: Vec<String>,
}

/// An apply that didn't start: the status to show, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct ApplyFailure {
    /// `manual-download` without a bundle to replace (L1025-1031); else the
    /// error classified as the TS does (L1062-1064): `blocked-app-management`
    /// for a permission denial on macOS, `error` otherwise.
    pub status: UpdaterStatus,
    pub reason: String,
}

impl ApplyFailure {
    fn classified(message: String, platform: &str) -> ApplyFailure {
        ApplyFailure {
            status: classify_updater_error(&message, platform),
            reason: message,
        }
    }
}

/// `applyCustomStaged` (L1023-1065): swaps `staged` in for the running
/// bundle once this process is gone, and relaunches it. See the module
/// docs; on `Ok` the caller quits (after [`QUIT_DELAY`]).
pub fn apply(staged: &Staged, opts: &ApplyOptions<'_>) -> Result<Applied, ApplyFailure> {
    let Some(target) = opts.running_bundle else {
        return Err(ApplyFailure {
            status: manual_download(&staged.label),
            reason: "not running from a .app bundle".to_string(),
        });
    };
    // The staged bundle's path carries the feed's label: it must still be
    // inside the staging directory, as the stage made it.
    let root = node_path::resolve(&[&staged.staging_dir]);
    let new_app = node_path::resolve(&[&root, &staged.app]);
    if !new_app.starts_with(&format!("{root}/")) {
        return Err(ApplyFailure {
            status: manual_download(&staged.label),
            reason: format!("the staged update is outside {root} ({})", staged.app),
        });
    }
    if !std::fs::metadata(&new_app).is_ok_and(|m| m.is_dir()) {
        return Err(ApplyFailure {
            status: manual_download(&staged.label),
            reason: format!("the staged update is gone ({new_app})"),
        });
    }
    let cleared = clear_staged_bundles(&root, Some(&staged.extract_dir));

    let log_path = node_path::join(&[opts.marker_dir, SELF_REPLACE_LOG]);
    // An earlier swap's reason isn't this one's.
    let _ = std::fs::remove_file(swap_failure_path(&log_path));
    let script = SwapScript::new(opts.pid, &new_app, target, &log_path)
        .with_open_bin(opts.open_bin)
        .build();
    let script_path = node_path::resolve(&[&root, SWAP_SCRIPT_FILE]);
    write_script(&script_path, &script)
        .map_err(|e| ApplyFailure::classified(e.message, opts.platform))?;

    // L1042-1056: the marker the next launch reads, with the bundle's inode
    // so a same-version re-release can be judged too.
    let pending = persist_pending_update(
        opts.marker_dir,
        &PendingTarget {
            version: &staged.target_version,
            release: staged.target_release,
            tag: Some(&staged.tag),
            bundle_ino: bundle_ino(target),
        },
        opts.now,
    )
    .map_err(|e| e.message);

    let child = match spawn_detached(opts.bash, &script_path) {
        Ok(child) => child,
        Err(e) => {
            if pending.is_ok() {
                let _ =
                    std::fs::remove_file(node_path::join(&[opts.marker_dir, PENDING_UPDATE_FILE]));
            }
            let code = node_fs::code(&e).unwrap_or_else(|| e.to_string());
            return Err(ApplyFailure::classified(
                format!("spawn {} {code}", opts.bash),
                opts.platform,
            ));
        }
    };
    Ok(Applied {
        child,
        script_path,
        log_path,
        pending,
        cleared,
    })
}

/// `fs.writeFileSync(path, script, { mode: 0o755 })`, except that whatever
/// is at `path` (a stale script, a symlink) is removed first and the file is
/// created new, so the write never goes through a link.
fn write_script(path: &str, script: &str) -> Result<(), FsError> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir()) {
        std::fs::remove_file(path).map_err(|e| FsError::new(&e, "unlink", Some(path), None))?;
    }
    let mut file = open_new(path).map_err(|e| FsError::new(&e, "open", Some(path), None))?;
    file.write_all(script.as_bytes())
        .map_err(|e| FsError::new(&e, "write", None, None))
}

fn open_new(path: &str) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o755);
    o.open(path)
}

/// `spawn("/bin/bash", [script], { detached: true, stdio: "ignore" })` and
/// `unref()` (L1057-1058): `bash` with the script's path as its one
/// argument (an argv, no shell string), stdin, stdout and stderr on
/// `/dev/null` (the script logs to its own file).
///
/// `detached` is `setsid()` in the child, as Node does it: the script leads
/// a new session with no controlling terminal, so neither the app's quit
/// nor a terminal it was started from (a hang-up, Ctrl-C to its process
/// group) reaches it. `process_group(0)` would keep it in the terminal's
/// session. The hook makes this a fork, so [`claudius_agent::prepare_fork`]
/// runs first (macOS's atfork hazard), and the child drops any descriptor
/// another thread leaked without close-on-exec
/// ([`claudius_agent::close_leaked_fds`]), as `claudius_core::shell` does:
/// the script outlives the app and must not hold its sockets open.
fn spawn_detached(bash: &str, script: &str) -> std::io::Result<Child> {
    let mut cmd = Command::new(bash);
    cmd.arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        claudius_agent::prepare_fork();
        // SAFETY: setsid, fcntl and close are async-signal-safe and touch
        // no Rust state.
        unsafe {
            cmd.pre_exec(|| {
                // Never fails in a fresh fork (it is no group leader);
                // Node's libuv ignores the result too.
                let _ = rustix::process::setsid();
                claudius_agent::close_leaked_fds()
            });
        }
    }
    cmd.spawn()
}

/// `openAppManagementSettings` (L587-603): opens System Settings at App
/// Management through `open_bin` ([`OPEN_BIN`] in the app) with the link as
/// its one argument, and Privacy & Security's root when that fails. Off
/// macOS it does nothing (`Ok(None)`). `Ok(Some(url))` is the link that
/// opened; `Err` why neither did (the TS swallows both failures).
pub async fn open_app_management_settings(
    platform: &str,
    open_bin: &str,
) -> Result<Option<&'static str>, String> {
    if platform != "darwin" {
        return Ok(None);
    }
    let mut why = String::new();
    for url in [APP_MANAGEMENT_URL, PRIVACY_SECURITY_URL] {
        match run_tool(open_bin, &[url], OPEN_TIMEOUT).await {
            Ok(()) => return Ok(Some(url)),
            Err(e) => why = e,
        }
    }
    Err(why)
}
