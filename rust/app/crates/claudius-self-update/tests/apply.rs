//! The apply step (U19e) for real, on fake bundles in a temp dir:
//! updater.ts's `applyCustomStaged` (L1023-1065) writes the swap script,
//! the pending marker and starts `/bin/bash <script>` detached; the script
//! (`buildSwapScript`, self-replace-mac.ts L87-114) waits for the pid,
//! swaps the bundle and relaunches it.
//!
//! Nothing here can launch an app or touch a real one: every script's
//! `open` is a recorder in the temp dir that writes its argv to a file, the
//! pid the script waits for is a throwaway `sleep` this test spawned (and
//! kills), and every bundle, marker and log lives in the temp dir. The
//! script never signals its pid (`kill -0` only probes it).
#![cfg(target_os = "macos")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use claudius_self_update::{
    ApplyFailure, ApplyOptions, BASH_BIN, LaunchCheck, OPEN_BIN, QUIT_DELAY, SWAP_SCRIPT_FILE,
    Staged, SwapScript, UpdaterStatus, apply, check_after_launch, marker_dir,
};
use tempfile::TempDir;

const LABEL: &str = "0.3.330.1";
const TAG: &str = "v0.3.330.1";
const VERSION: &str = "0.3.330";
const NOW: f64 = 1_765_000_000_000.;
/// A pid no process has (macOS's pids stay below 100000), for the cases
/// whose script never runs.
const NO_PID: u32 = 999_998;
const MANUAL: &str = r#"{"kind":"manual-download","version":"0.3.330.1","url":"https://github.com/filipegarcia/claudius/releases/latest"}"#;

// ---- the throwaway pid, the recorder, the bundles --------------------------------

/// A `sleep` this test spawned, for the script to wait on. Killed (and
/// reaped, so `kill -0` stops seeing it) by [`Sleeper::end`] or on drop.
struct Sleeper(Child);

impl Sleeper {
    fn spawn() -> Sleeper {
        let child = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Sleeper(child)
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    fn end(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        self.end();
    }
}

/// Waits (at most `limit`) for a script this test started to finish on
/// its own; it is never killed.
fn wait_for(child: &mut Child, limit: Duration) -> ExitStatus {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(start.elapsed() < limit, "the script is still running");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn s(p: &Path) -> String {
    p.to_str().unwrap().to_string()
}

/// An `open` stand-in: appends `[arg][arg]..` and a newline to `<dir>/open.argv`
/// per call, and exits 0.
fn recorder(dir: &Path) -> (String, PathBuf) {
    let bin = dir.join("bin/open-recorder");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    let log = dir.join("open.argv");
    let l = s(&log);
    std::fs::write(
        &bin,
        format!("#!/bin/bash\nprintf '[%s]' \"$@\" >> '{l}'\necho >> '{l}'\n"),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    (s(&bin), log)
}

/// The tests' `/bin/bash`: refuses (exit 97) a script that would run the
/// real `open`, so no mistake (or mutant) in the script's making can launch
/// anything; records what its stdin, stdout and stderr are, to
/// `<dir>/bash.stdio`, and the inode of every descriptor it passes on to a
/// child, to `<dir>/bash.fds`; then runs the script with the real bash, in
/// the same process.
fn guard(dir: &Path) -> (String, PathBuf) {
    let bin = dir.join("bin/bash-guard");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    let stdio = dir.join("bash.stdio");
    let real = "/usr/bin/open";
    std::fs::write(
        &bin,
        format!(
            "#!/bin/bash\n\
             if /usr/bin/grep -q '{real}' \"$1\"; then echo refused >&2; exit 97; fi\n\
             /usr/bin/stat -L -f '%HT %Hr,%Lr' /dev/fd/0 /dev/fd/3 /dev/fd/4 3>&1 4>&2 > '{}'\n\
             /usr/bin/stat -L -f '%i' /dev/fd/* > '{}' 2>/dev/null\n\
             exec {BASH_BIN} \"$@\"\n",
            s(&stdio),
            s(&dir.join("bash.fds"))
        ),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    (s(&bin), stdio)
}

/// `stat`'s line for `/dev/null`, three times: what the guard records when
/// the script's stdio is all `/dev/null`.
fn null_stdio() -> String {
    let out = Command::new("/usr/bin/stat")
        .args(["-L", "-f", "%HT %Hr,%Lr", "/dev/null"])
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().repeat(3)
}

/// `<dir>/<name>`: an executable, a framework symlink and `version.txt`
/// holding `version`; the new bundle also carries an extended attribute,
/// which the swap strips.
fn make_app(dir: &Path, name: &str, version: &str, tagged: bool) -> PathBuf {
    let app = dir.join(name);
    let macos = app.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).unwrap();
    std::fs::create_dir_all(app.join("Contents/Resources")).unwrap();
    std::fs::write(app.join("Contents/Resources/version.txt"), version).unwrap();
    let exe = macos.join("Claudius");
    std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let versions = app.join("Contents/Frameworks/X.framework/Versions");
    std::fs::create_dir_all(versions.join("A")).unwrap();
    std::os::unix::fs::symlink("A", versions.join("Current")).unwrap();
    if tagged {
        let out = Command::new("/usr/bin/xattr")
            .args(["-w", "com.claudius.test", "1"])
            .arg(&exe)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    app
}

fn has_test_xattr(path: &Path) -> bool {
    Command::new("/usr/bin/xattr")
        .args(["-p", "com.claudius.test"])
        .arg(path)
        .output()
        .unwrap()
        .status
        .success()
}

fn ino(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).unwrap().ino()
}

fn version_of(app: &Path) -> String {
    std::fs::read_to_string(app.join("Contents/Resources/version.txt")).unwrap()
}

/// The temp world: `home/` (the marker directory under it), the installed
/// bundle `Applications/Claudius.app`, and the staging directory with the
/// staged bundle, as the stage (U19d) leaves them.
struct World {
    _tmp: TempDir,
    root: PathBuf,
    markers: String,
    target: PathBuf,
    staging: PathBuf,
    staged: Staged,
    open_bin: String,
    argv: PathBuf,
    bash: String,
    stdio: PathBuf,
}

fn world() -> World {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().to_path_buf();
    let markers = marker_dir(&s(&root.join("home")));
    std::fs::create_dir_all(root.join("Applications")).unwrap();
    let target = make_app(&root.join("Applications"), "Claudius.app", "old", false);
    let staging = root.join("staging");
    let extract = staging.join(format!("claudius-update-{LABEL}"));
    std::fs::create_dir_all(&extract).unwrap();
    let app = make_app(&extract, "Claudius.app", "new", true);
    let (open_bin, argv) = recorder(&root);
    let (bash, stdio) = guard(&root);
    let staged = Staged {
        app: s(&app),
        extract_dir: s(&extract),
        staging_dir: s(&staging),
        label: LABEL.to_string(),
        tag: TAG.to_string(),
        target_version: VERSION.to_string(),
        target_release: Some(1.),
    };
    World {
        _tmp: tmp,
        root,
        markers,
        target,
        staging,
        staged,
        open_bin,
        argv,
        bash,
        stdio,
    }
}

impl World {
    /// The options every test applies with: the recorder as `open`, never
    /// the real one.
    fn opts<'a>(&'a self, pid: u32, bash: &'a str) -> ApplyOptions<'a> {
        let opts = ApplyOptions {
            marker_dir: &self.markers,
            running_bundle: self.target.to_str(),
            pid,
            open_bin: &self.open_bin,
            bash,
            platform: "darwin",
            now: NOW,
        };
        assert_ne!(opts.open_bin, OPEN_BIN);
        assert!(!opts.open_bin.contains("/usr/bin/open"));
        opts
    }

    fn marker_path(&self) -> PathBuf {
        Path::new(&self.markers).join("pending-update.json")
    }

    fn script_path(&self) -> PathBuf {
        self.staging.join(SWAP_SCRIPT_FILE)
    }

    fn calls(&self) -> Option<String> {
        std::fs::read_to_string(&self.argv).ok()
    }
}

fn status_json(f: &ApplyFailure) -> String {
    serde_json::to_string(&f.status).unwrap()
}

// ---- the swap, end to end ---------------------------------------------------------

#[test]
fn apply_swaps_the_bundle_after_the_pid_exits_relaunches_it_and_the_next_launch_agrees() {
    let w = world();
    // What earlier stages left: another label's bundle and a partial
    // download. Everything else in the directory stays.
    let older = w.staging.join("claudius-update-0.3.329.0");
    make_app(&older, "Claudius.app", "older", false);
    std::fs::write(w.staging.join("Claudius-0.3.329-mac-arm64.zip.part"), "x").unwrap();
    std::fs::write(w.staging.join("notes.txt"), "keep").unwrap();

    // A descriptor another thread opened without close-on-exec: the
    // script, which outlives the app, must not inherit it.
    let leaked_path = w.root.join("leaked.txt");
    std::fs::write(&leaked_path, "held").unwrap();
    let leaked = std::fs::File::open(&leaked_path).unwrap();
    rustix::io::fcntl_setfd(&leaked, rustix::io::FdFlags::empty()).unwrap();

    let mut sleeper = Sleeper::spawn();
    let old_ino = ino(&w.target);
    let mut applied = apply(&w.staged, &w.opts(sleeper.pid(), &w.bash)).unwrap();

    // The script: the TS's, with the recorder as `open`, created 0755.
    let log_path = format!("{}/self-replace.log", w.markers);
    assert_eq!(applied.log_path, log_path);
    assert_eq!(applied.script_path, s(&w.script_path()));
    let script = std::fs::read_to_string(w.script_path()).unwrap();
    let want = SwapScript::new(sleeper.pid(), &w.staged.app, &s(&w.target), &log_path)
        .with_open_bin(&w.open_bin)
        .build();
    assert_eq!(script, want);
    assert!(!script.contains("/usr/bin/open"));
    let mode = std::fs::metadata(w.script_path())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o100, 0o100, "{mode:o}");

    // The marker, as the TS's JSON, with the old bundle's inode.
    let marker = std::fs::read_to_string(w.marker_path()).unwrap();
    assert_eq!(
        marker,
        format!(
            r#"{{"targetVersion":"0.3.330","attemptedAt":1765000000000,"targetRelease":1,"targetTag":"v0.3.330.1","bundleIno":{old_ino}}}"#
        )
    );
    assert_eq!(
        serde_json::to_string(applied.pending.as_ref().unwrap()).unwrap(),
        marker
    );

    // The older stages' leftovers are gone; the staged bundle stays.
    assert_eq!(
        applied.cleared,
        vec![
            s(&w.staging.join("Claudius-0.3.329-mac-arm64.zip.part")),
            s(&older),
        ]
    );
    assert!(!older.exists());
    assert!(Path::new(&w.staged.app).is_dir());
    assert!(w.staging.join("notes.txt").is_file());

    // `bash` leads a session (and process group) of its own.
    let pid = rustix::process::Pid::from_child(&applied.child);
    assert_eq!(rustix::process::getsid(Some(pid)).unwrap(), pid);
    assert_eq!(rustix::process::getpgid(Some(pid)).unwrap(), pid);

    // While the pid lives, nothing is swapped and nothing opened.
    std::thread::sleep(Duration::from_millis(800));
    assert!(applied.child.try_wait().unwrap().is_none());
    assert_eq!(version_of(&w.target), "old");
    assert_eq!(w.calls(), None);

    // The app is gone: the script swaps and relaunches.
    sleeper.end();
    let status = wait_for(&mut applied.child, Duration::from_secs(60));
    assert!(status.success(), "{status:?}");
    assert_eq!(version_of(&w.target), "new");
    assert_ne!(ino(&w.target), old_ino);
    assert!(!Path::new(&format!("{}.new", s(&w.target))).exists());
    let exe = w.target.join("Contents/MacOS/Claudius");
    assert!(!has_test_xattr(&exe), "quarantine and the rest stripped");
    assert_eq!(
        std::fs::metadata(&exe).unwrap().permissions().mode() & 0o111,
        0o111
    );
    assert_eq!(
        std::fs::read_link(
            w.target
                .join("Contents/Frameworks/X.framework/Versions/Current")
        )
        .unwrap(),
        Path::new("A")
    );
    assert_eq!(w.calls().unwrap(), format!("[{}]\n", s(&w.target)));
    // stdin, stdout and stderr were all /dev/null.
    assert_eq!(std::fs::read_to_string(&w.stdio).unwrap(), null_stdio());
    // ...and the leaked descriptor was closed in it, where a plain spawn
    // passes it on.
    let leaked_ino = ino(&leaked_path).to_string();
    let fds = w.root.join("bash.fds");
    let held = |text: String| text.lines().any(|l| l == leaked_ino);
    assert!(!held(std::fs::read_to_string(&fds).unwrap()));
    let empty = w.root.join("empty.sh");
    std::fs::write(&empty, "").unwrap();
    let plain = Command::new(&w.bash)
        .arg(&empty)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(plain.success());
    assert!(held(std::fs::read_to_string(&fds).unwrap()));
    drop(leaked);
    let log = std::fs::read_to_string(&log_path).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2, "{log}");
    assert!(lines[0].starts_with("[swap] ") && lines[0].ends_with(" starting"));
    assert_eq!(lines[1], "[swap] swapped; relaunching");
    // The script copies the staged bundle; it is the next launch's to clear.
    assert!(Path::new(&w.staged.app).is_dir());

    // The next launch: the new build baked another counter (0), but the
    // bundle's inode changed, so the swap took; the re-release is recorded
    // and the staged copy cleared.
    let report = check_after_launch(&LaunchCheck {
        marker_dir: &w.markers,
        platform: "darwin",
        current_version: VERSION,
        current_release: Some(0.),
        running_bundle: w.target.to_str(),
        staging_dir: w.staging.to_str(),
        now: NOW + 60_000.,
    });
    assert_eq!(report.status, None);
    assert_eq!(
        report.recorded.map(|r| (r.tag, r.version)),
        Some((TAG.to_string(), VERSION.to_string()))
    );
    assert_eq!(report.cleared, vec![w.staged.extract_dir.clone()]);
    assert!(!w.marker_path().exists());
    assert_eq!(
        std::fs::read_to_string(Path::new(&w.markers).join("installed-release.json")).unwrap(),
        r#"{"tag":"v0.3.330.1","version":"0.3.330"}"#
    );
    assert!(w.script_path().is_file());
    assert!(w.staging.join("notes.txt").is_file());
}

#[test]
fn the_script_reopens_the_old_bundle_when_the_copy_fails() {
    // self-replace-mac.ts L103: `ditto` fails,
    // so the old app is reopened, untouched, and the script exits 1.
    let w = world();
    let mut sleeper = Sleeper::spawn();
    let pid = sleeper.pid();
    sleeper.end();
    let log = format!("{}/swap.log", s(&w.root));
    // A folder it may not read in: `ditto` stops after it began to copy.
    let half = w.root.join("half/Claudius.app");
    let locked = half.join("Contents/locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(half.join("Contents/a"), "a").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let script = SwapScript::new(pid, &s(&half), &s(&w.target), &log)
        .with_open_bin(&w.open_bin)
        .build();
    let path = w.root.join("swap.sh");
    std::fs::write(&path, script).unwrap();
    let out = Command::new(&w.bash)
        .arg(&path)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(version_of(&w.target), "old");
    // GF402: nothing is left beside the app, and the reason is kept.
    assert!(!Path::new(&format!("{}.new", s(&w.target))).exists());
    let why = std::fs::read_to_string(format!("{log}.failed")).unwrap();
    assert!(why.contains("Permission denied"), "{why}");
    assert_eq!(w.calls().unwrap(), format!("[{}]\n", s(&w.target)));
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("[swap] ditto failed\n"), "{text}");
    assert!(!text.contains("swapped"), "{text}");
}

#[test]
fn the_guard_refuses_a_script_that_would_run_the_real_open() {
    let w = world();
    let made = w.root.join("ran");
    let path = w.root.join("would-open.sh");
    let open = ["/usr/bin/", "op", "en"].concat();
    std::fs::write(
        &path,
        format!("#!/bin/bash\ntouch '{}'\n{open} /nowhere\n", s(&made)),
    )
    .unwrap();
    let out = Command::new(&w.bash).arg(&path).output().unwrap();
    assert_eq!(out.status.code(), Some(97), "{out:?}");
    assert!(!made.exists());
}

#[test]
fn the_caller_quits_250_ms_after_the_script_starts() {
    // L1060-1061: `setTimeout(() => app.quit(), 250)`.
    assert_eq!(QUIT_DELAY, Duration::from_millis(250));
    assert_eq!(BASH_BIN, "/bin/bash");
    assert_eq!(SWAP_SCRIPT_FILE, "claudius-swap.sh");
}

// ---- what apply refuses, and how it fails ----------------------------------------

#[test]
fn without_a_bundle_to_replace_apply_is_manual_download_and_does_nothing() {
    // L1025-1031.
    let w = world();
    let opts = ApplyOptions {
        running_bundle: None,
        ..w.opts(NO_PID, "/usr/bin/false")
    };
    let failure = apply(&w.staged, &opts).unwrap_err();
    assert_eq!(status_json(&failure), MANUAL);
    assert_eq!(failure.reason, "not running from a .app bundle");
    assert!(!w.script_path().exists());
    assert!(!w.marker_path().exists());
    assert!(!Path::new(&w.markers).exists());
}

#[test]
fn a_staged_bundle_that_is_gone_is_manual_download_before_anything_is_written() {
    let w = world();
    std::fs::remove_dir_all(&w.staged.extract_dir).unwrap();
    let failure = apply(&w.staged, &w.opts(NO_PID, "/usr/bin/false")).unwrap_err();
    assert_eq!(status_json(&failure), MANUAL);
    assert_eq!(
        failure.reason,
        format!("the staged update is gone ({})", w.staged.app)
    );
    assert!(!w.script_path().exists());
    assert!(!w.marker_path().exists());
    // A plain file where the bundle should be is gone too.
    std::fs::create_dir_all(&w.staged.extract_dir).unwrap();
    std::fs::write(&w.staged.app, "not a bundle").unwrap();
    let failure = apply(&w.staged, &w.opts(NO_PID, "/usr/bin/false")).unwrap_err();
    assert_eq!(status_json(&failure), MANUAL);
    assert!(!w.marker_path().exists());
}

#[test]
fn a_staged_bundle_outside_the_staging_directory_is_refused() {
    // Its path carries the feed's label: it must still resolve inside.
    let w = world();
    for app in [
        s(&w.target),
        format!("{}/../Applications/Claudius.app", s(&w.staging)),
        format!("{}/", s(&w.staging)),
        "relative/../../x.app".to_string(),
    ] {
        let staged = Staged {
            app: app.clone(),
            ..w.staged.clone()
        };
        let failure = apply(&staged, &w.opts(NO_PID, "/usr/bin/false")).unwrap_err();
        assert_eq!(status_json(&failure), MANUAL, "{app}");
        assert!(
            failure.reason.starts_with("the staged update is outside "),
            "{app}: {}",
            failure.reason
        );
    }
    // A relative one inside is taken against the staging directory.
    let staged = Staged {
        app: format!("claudius-update-{LABEL}/Claudius.app"),
        ..w.staged.clone()
    };
    let mut applied = apply(&staged, &w.opts(NO_PID, "/usr/bin/true")).unwrap();
    assert!(wait_for(&mut applied.child, Duration::from_secs(10)).success());
    let script = std::fs::read_to_string(w.script_path()).unwrap();
    assert!(
        script.contains(&format!("NEW='{}'\n", w.staged.app)),
        "{script}"
    );
    assert_eq!(version_of(&w.target), "old");
    assert_eq!(w.calls(), None);
}

#[test]
fn the_staging_directory_is_resolved_as_given() {
    // `..` and a trailing slash: the script goes in the directory itself,
    // and the bundle is found inside it.
    let w = world();
    let staged = Staged {
        staging_dir: format!("{}/staging/../staging/", s(&w.root)),
        ..w.staged.clone()
    };
    let mut applied = apply(&staged, &w.opts(NO_PID, "/usr/bin/true")).unwrap();
    assert!(wait_for(&mut applied.child, Duration::from_secs(10)).success());
    assert_eq!(applied.script_path, s(&w.script_path()));
    let script = std::fs::read_to_string(w.script_path()).unwrap();
    assert!(
        script.contains(&format!("NEW='{}'\n", w.staged.app)),
        "{script}"
    );
}

#[test]
fn a_script_that_cannot_be_written_is_classified_as_the_ts_does() {
    // L1062-1064: `classifyUpdaterError(err.message)`; Node's text, so a
    // denial is App Management's on macOS.
    let w = world();
    std::fs::set_permissions(&w.staging, std::fs::Permissions::from_mode(0o500)).unwrap();
    let denied = apply(&w.staged, &w.opts(NO_PID, "/usr/bin/false"));
    let linux = apply(
        &w.staged,
        &ApplyOptions {
            platform: "linux",
            ..w.opts(NO_PID, "/usr/bin/false")
        },
    );
    std::fs::set_permissions(&w.staging, std::fs::Permissions::from_mode(0o755)).unwrap();
    let message = format!("EACCES: permission denied, open '{}'", s(&w.script_path()));
    let denied = denied.unwrap_err();
    assert_eq!(
        denied.status,
        UpdaterStatus::BlockedAppManagement {
            message: message.clone()
        }
    );
    assert_eq!(denied.reason, message);
    assert_eq!(
        linux.unwrap_err().status,
        UpdaterStatus::Error {
            message: message.clone()
        }
    );
    assert!(!w.marker_path().exists());

    // A directory in the script's place is not removed: EEXIST, an error.
    std::fs::create_dir_all(w.script_path()).unwrap();
    let failure = apply(&w.staged, &w.opts(NO_PID, "/usr/bin/false")).unwrap_err();
    assert_eq!(
        failure.status,
        UpdaterStatus::Error {
            message: format!(
                "EEXIST: file already exists, open '{}'",
                s(&w.script_path())
            )
        }
    );
    assert!(!w.marker_path().exists());
}

#[test]
fn a_shell_that_cannot_start_is_an_error_and_takes_its_marker_back() {
    let w = world();
    let bash = s(&w.root.join("no-such-bash"));
    let failure = apply(&w.staged, &w.opts(NO_PID, &bash)).unwrap_err();
    assert_eq!(
        failure.status,
        UpdaterStatus::Error {
            message: format!("spawn {bash} ENOENT")
        }
    );
    // The script was written; the marker that would blame App Management
    // on the next launch is gone again.
    assert!(w.script_path().is_file());
    assert!(!w.marker_path().exists());
    assert!(Path::new(&w.markers).is_dir());
}

#[test]
fn a_stale_script_or_a_symlink_in_its_place_is_replaced_never_written_through() {
    // `/usr/bin/true` stands in for bash: it ignores the script, so nothing
    // is swapped.
    let w = world();
    let victim = w.root.join("victim.txt");
    std::fs::write(&victim, "untouched").unwrap();
    std::os::unix::fs::symlink(&victim, w.script_path()).unwrap();
    let mut applied = apply(&w.staged, &w.opts(NO_PID, "/usr/bin/true")).unwrap();
    assert!(wait_for(&mut applied.child, Duration::from_secs(10)).success());
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "untouched");
    let meta = std::fs::symlink_metadata(w.script_path()).unwrap();
    assert!(meta.is_file());
    let first = std::fs::read_to_string(w.script_path()).unwrap();
    assert!(first.starts_with("#!/bin/bash\n"));
    assert!(first.contains("PID=999998\n"));

    // Applied again: the old script is replaced, not appended to.
    let mut again = apply(&w.staged, &w.opts(NO_PID + 1, "/usr/bin/true")).unwrap();
    assert!(wait_for(&mut again.child, Duration::from_secs(10)).success());
    let second = std::fs::read_to_string(w.script_path()).unwrap();
    assert_eq!(second, first.replace("PID=999998\n", "PID=999999\n"));
    assert_eq!(version_of(&w.target), "old");
    assert_eq!(w.calls(), None);
}

#[test]
fn a_marker_that_cannot_be_written_does_not_stop_the_swap() {
    // L443-445: the TS logs it and goes on.
    let w = world();
    std::fs::create_dir_all(Path::new(&w.markers).parent().unwrap()).unwrap();
    std::fs::write(&w.markers, "a file where the directory goes").unwrap();
    let mut applied = apply(&w.staged, &w.opts(NO_PID, "/usr/bin/true")).unwrap();
    assert!(wait_for(&mut applied.child, Duration::from_secs(10)).success());
    let why = applied.pending.unwrap_err();
    assert!(
        why.starts_with("EEXIST: file already exists, mkdir"),
        "{why}"
    );
}
