//! CC 2.1.335 (f5c5aa40): an I/O error never resets `updater.json` to the
//! defaults. The updater half of
//! `tests/unit/cc-parity-2.1.335-store-io-error.test.ts`, on a real file
//! under a temp `$HOME`.
//!
//! Where the TS mocks `fs.readFile` to reject with `EIO`, the file here is
//! made write-only (mode 0200): the read fails with `EACCES`, and a write
//! in place would still go through, as with the TS's mock, so a patch that
//! fell back to the defaults would show.
#![cfg(unix)]

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

use claudius_core::paths;
use claudius_core::updater::settings::{self, SettingsPatch, StatePatch, UpdaterSettings};
use serde_json::Value;

/// One temp `$HOME` for the binary (the override is first-call-wins); the
/// tests share it, so they run one at a time, each on a fresh
/// `~/.claude/.claudius`.
fn fresh_home() -> MutexGuard<'static, ()> {
    static HOME: OnceLock<tempfile::TempDir> = OnceLock::new();
    static SERIAL: Mutex<()> = Mutex::new(());
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    HOME.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap().join("home");
        std::fs::create_dir_all(&home).unwrap();
        assert!(paths::set_home_override(home));
        dir
    });
    let file = PathBuf::from(settings::settings_path());
    // Guard: never touch the developer's real updater.json.
    assert!(file.starts_with(std::env::temp_dir().canonicalize().unwrap()));
    let dir = file.parent().unwrap();
    if dir.exists() {
        std::fs::remove_dir_all(dir).unwrap();
    }
    guard
}

const USER_FILE: &str = r#"{
  "mode": "disabled",
  "remote": "upstream",
  "branch": "stable",
  "intervalHours": 6,
  "state": {
    "lastCheckAt": 123,
    "status": {
      "kind": "idle"
    }
  }
}
"#;

fn seed(text: &str) -> String {
    let file = settings::settings_path();
    std::fs::create_dir_all(PathBuf::from(&file).parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
    file
}

fn chmod(p: &str, mode: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Mode 0200 blocks the read only for a non-root user.
fn read_blocked(file: &str) -> bool {
    let blocked = std::fs::read(file).is_err();
    if !blocked {
        eprintln!("skipped: running as root, a mode-0200 file still reads");
    }
    blocked
}

#[test]
fn a_missing_file_still_reads_as_the_defaults_and_a_patch_creates_it() {
    let _home = fresh_home();
    assert_eq!(
        settings::get_updater_settings().unwrap(),
        UpdaterSettings::default()
    );
    settings::patch_updater_state(&StatePatch {
        last_check_at: Some(Some(5.0)),
        ..Default::default()
    })
    .unwrap();
    let written: Value =
        serde_json::from_str(&std::fs::read_to_string(settings::settings_path()).unwrap()).unwrap();
    assert_eq!(written["state"]["lastCheckAt"], 5);
}

#[test]
fn a_read_error_is_an_error_not_the_defaults() {
    let _home = fresh_home();
    let file = seed(USER_FILE);
    chmod(&file, 0o200);
    if !read_blocked(&file) {
        return chmod(&file, 0o644);
    }
    let got = settings::get_updater_settings();
    let file_read = settings::read_updater_file();
    let state = settings::get_updater_state();
    chmod(&file, 0o644);
    let e = got.unwrap_err();
    assert_eq!(e.code.as_deref(), Some("EACCES"));
    assert_eq!(
        e.message,
        format!("EACCES: permission denied, open '{file}'")
    );
    assert!(file_read.is_err());
    assert!(state.is_err());
    // The next read (the drive recovered) sees the user's settings.
    assert_eq!(settings::get_updater_settings().unwrap().mode, "disabled");
}

#[test]
fn no_patch_writes_over_a_file_it_could_not_read() {
    let _home = fresh_home();
    let file = seed(USER_FILE);
    chmod(&file, 0o200);
    if !read_blocked(&file) {
        return chmod(&file, 0o644);
    }
    let state = settings::patch_updater_state(&StatePatch {
        last_check_at: Some(Some(1e12)),
        ..Default::default()
    });
    let status = settings::set_updater_status(settings::checking(1));
    let knobs = settings::patch_updater_settings(&SettingsPatch {
        interval_hours: Some(12.0),
        ..Default::default()
    });
    chmod(&file, 0o644);
    for (what, code) in [
        ("patchUpdaterState", state.map(|_| ()).unwrap_err().code),
        ("setUpdaterStatus", status.unwrap_err().code),
        ("patchUpdaterSettings", knobs.map(|_| ()).unwrap_err().code),
    ] {
        assert_eq!(code.as_deref(), Some("EACCES"), "{what}");
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), USER_FILE);
}

#[test]
fn a_file_that_cant_be_used_only_notifies_until_the_user_chooses() {
    let _home = fresh_home();
    for text in [
        r#"{"mode": "disabled", "#,
        "{\"mode\": \"disabled\" // off\n}",
        r#"{"mode": "Disabled", "branch": "dev"}"#,
        r#"{"mode": 5}"#,
        "",
    ] {
        let path = seed(text);
        assert_eq!(
            settings::get_updater_settings().unwrap().mode,
            "notify-only"
        );
        let problem = settings::get_updater_state().unwrap().last_error.unwrap();
        assert!(problem.contains("updater.json can't be used"), "{problem}");
        settings::patch_updater_state(&StatePatch {
            last_check_at: Some(Some(5.0)),
            last_error: Some(None),
            ..Default::default()
        })
        .unwrap();
        settings::patch_updater_settings(&SettingsPatch::default()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        let state = settings::get_updater_state().unwrap();
        assert_eq!(state.last_check_at, Some(5.0));
        assert_eq!(state.last_error, Some(problem));
        // The Updater page saves over it.
        let saved = settings::patch_updater_settings(&SettingsPatch {
            mode: Some("disabled".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(saved.mode, "disabled");
        let file = settings::read_updater_file().unwrap();
        assert_eq!(file.settings.mode, "disabled");
        assert_eq!(file.state.last_error, None);
    }
}

#[test]
fn a_byte_order_mark_doesnt_hide_the_settings() {
    let _home = fresh_home();
    seed("\u{feff}{\"mode\": \"disabled\", \"branch\": \"dev\"}");
    let s = settings::get_updater_settings().unwrap();
    assert_eq!((s.mode.as_str(), s.branch.as_str()), ("disabled", "dev"));
}

#[test]
fn writes_replace_the_file_whole_and_leave_no_temp_files() {
    let _home = fresh_home();
    let file = seed(USER_FILE);
    let ino = std::fs::metadata(&file).unwrap().ino();
    settings::patch_updater_settings(&SettingsPatch {
        interval_hours: Some(12.0),
        ..Default::default()
    })
    .unwrap();
    let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(parsed["mode"], "disabled");
    assert_eq!(parsed["intervalHours"], 12);
    // A temp file renamed over it, never a write in place.
    assert_ne!(std::fs::metadata(&file).unwrap().ino(), ino);
    let dir = PathBuf::from(&file).parent().unwrap().to_owned();
    let names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["updater.json"]);
}

#[tokio::test]
async fn git_is_only_started_with_names() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().to_str().unwrap();
    for (remote, branch, what) in [("-x", "main", "remote"), ("origin", " -x", "branch")] {
        for result in [
            claudius_core::updater::git::fetch(cwd, remote, branch).await,
            claudius_core::updater::git::pull_fast_forward(cwd, remote, branch).await,
        ] {
            let why = result.unwrap_err().message;
            assert!(
                why.contains(&format!("the updater's {what} isn't a name")),
                "{why}"
            );
        }
    }
}
