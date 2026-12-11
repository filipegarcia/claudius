//! The App Management link (U19e): updater.ts's
//! `openAppManagementSettings` (L587-603), `shell.openExternal` of the
//! Privacy & Security anchor, then its root when that fails. Here `open` by
//! argv, a recorder in a temp dir standing in for it: nothing opens.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use claudius_self_update::{
    APP_MANAGEMENT_URL, PRIVACY_SECURITY_URL, open_app_management_settings,
};
use tempfile::TempDir;

/// An `open` stand-in that appends `[arg]..` and a newline per call to
/// `<dir>/open.argv`, then exits with `fail_on`'s status for an argument
/// ending in `fail_on.0`, else 0.
fn recorder(dir: &Path, fail_on: &[(&str, &str)]) -> (String, PathBuf) {
    let bin = dir.join("open-recorder");
    let log = dir.join("open.argv");
    let l = log.to_str().unwrap();
    let mut script = format!("#!/bin/bash\nprintf '[%s]' \"$@\" >> '{l}'\necho >> '{l}'\n");
    for (suffix, exit) in fail_on {
        script.push_str(&format!(
            "case \"$1\" in *{suffix}) echo 'LSOpenURLsWithRole() failed' >&2; exit {exit};; esac\n"
        ));
    }
    script.push_str("exit 0\n");
    std::fs::write(&bin, script).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    (bin.to_str().unwrap().to_string(), log)
}

fn calls(log: &Path) -> Option<String> {
    std::fs::read_to_string(log).ok()
}

#[test]
fn the_links_are_the_ts_urls() {
    assert_eq!(
        APP_MANAGEMENT_URL,
        "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AppManagement"
    );
    assert_eq!(
        PRIVACY_SECURITY_URL,
        "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension"
    );
}

#[tokio::test]
async fn the_app_management_anchor_opens_with_the_link_as_the_one_argument() {
    let tmp = TempDir::new().unwrap();
    let (open, log) = recorder(tmp.path(), &[]);
    assert_eq!(
        open_app_management_settings("darwin", &open).await,
        Ok(Some(APP_MANAGEMENT_URL))
    );
    assert_eq!(calls(&log).unwrap(), format!("[{APP_MANAGEMENT_URL}]\n"));
}

#[tokio::test]
async fn a_failed_anchor_falls_back_to_privacy_and_security() {
    let tmp = TempDir::new().unwrap();
    let (open, log) = recorder(tmp.path(), &[("Privacy_AppManagement", "1")]);
    assert_eq!(
        open_app_management_settings("darwin", &open).await,
        Ok(Some(PRIVACY_SECURITY_URL))
    );
    assert_eq!(
        calls(&log).unwrap(),
        format!("[{APP_MANAGEMENT_URL}]\n[{PRIVACY_SECURITY_URL}]\n")
    );
}

#[tokio::test]
async fn when_neither_opens_it_says_why() {
    let tmp = TempDir::new().unwrap();
    let (open, log) = recorder(
        tmp.path(),
        &[
            ("Privacy_AppManagement", "1"),
            ("PrivacySecurity.extension", "3"),
        ],
    );
    assert_eq!(
        open_app_management_settings("darwin", &open).await,
        Err("LSOpenURLsWithRole() failed\n".to_string())
    );
    assert_eq!(calls(&log).unwrap().lines().count(), 2);

    // An `open` that can't start at all.
    let missing = tmp.path().join("no-such-open");
    let err = open_app_management_settings("darwin", missing.to_str().unwrap())
        .await
        .unwrap_err();
    assert!(err.contains("ENOENT"), "{err}");
}

#[tokio::test]
async fn off_macos_nothing_opens() {
    // L588: darwin only.
    let tmp = TempDir::new().unwrap();
    let (open, log) = recorder(tmp.path(), &[]);
    for platform in ["linux", "win32", ""] {
        assert_eq!(
            open_app_management_settings(platform, &open).await,
            Ok(None)
        );
    }
    assert_eq!(calls(&log), None);
}
