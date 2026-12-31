//! An update or a check that panics gives its place back (GF871): it says
//! so, `updater.json` isn't left on "applying" or "checking", and the next
//! one runs.
#![cfg(all(unix, debug_assertions))]

use std::process::Command;

use claudius_core::updater::{apply, detect, settings};
use claudius_core::{now_ms, paths};
use serde_json::json;

#[tokio::test]
async fn one_that_panicked_can_be_started_again() {
    let root = tempfile::tempdir().unwrap();
    let (install, home) = (root.path().join("install"), root.path().join("home"));
    std::fs::create_dir_all(&install).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    // A checkout without a commit or a remote: nothing to fetch or build.
    let mut git = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            git.env_remove(&k);
            // SAFETY: the one test here, before it starts anything.
            unsafe { std::env::remove_var(&k) };
        }
    }
    let made = git.args(["init", "-q"]).arg(&install).status().unwrap();
    assert!(made.success());
    // SAFETY: as above.
    unsafe { std::env::set_var("CLAUDIUS_INSTALL_ROOT", &install) };
    assert!(paths::set_home_override(home));

    detect::panic_next("check");
    let first = detect::check_for_updates().await;
    assert_eq!(first, Err("the check task went away".to_owned()));
    let state = settings::get_updater_state().unwrap();
    assert_eq!(state.status, settings::idle());
    assert_eq!(
        state.last_error.as_deref(),
        Some("the check task went away")
    );
    let second = detect::check_for_updates().await;
    assert!(second.is_ok(), "{second:?}");

    settings::set_updater_status(settings::applying(now_ms(), json!("ff-only"))).unwrap();
    detect::panic_next("apply");
    let gone = Err("the apply task went away".to_owned());
    assert_eq!(apply::apply_update(Default::default()).await, gone);
    assert!(apply::in_flight().is_none());
    let state = settings::get_updater_state().unwrap();
    assert_eq!(state.status, settings::idle());
    assert_eq!(
        state.last_error.as_deref(),
        Some("the apply task went away")
    );
    let second = apply::apply_update(Default::default()).await;
    assert_ne!(second, gone);
}
