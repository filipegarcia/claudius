//! GF92: a variable that isn't UTF-8 in this process's environment is read as
//! Node reads it, and stops neither a chat nor a commit message nor Doctor.
#![cfg(unix)]

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::os::unix::ffi::OsStrExt;
use std::sync::Arc;

use claudius_core::session::{SessionOptions, TurnStatus};
use claudius_core::session_manager::SessionManager;
use claudius_core::{engine_env, paths};
use serde_json::Value;

const NAME: &str = "CLAUDIUS_TEST_NOT_UTF8";

#[test]
fn a_variable_that_is_not_utf8_stops_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("env.json");
    // SAFETY: the only test of this binary, and its only thread so far.
    unsafe {
        std::env::set_var(NAME, std::ffi::OsStr::from_bytes(b"a\xffb"));
        std::env::set_var("FAKE_CLAUDE_ENV", &log);
    }
    assert!(paths::set_home_override(tmp.path().join("home")));
    assert!(paths::set_config_dir_override(tmp.path().join("config")));
    let want = Some("a\u{fffd}b");
    // The commit message and Doctor.
    assert_eq!(engine_env::engine_env().get(NAME).map(String::as_str), want);
    let env = claudius_agent::Options::default().to_env();
    assert_eq!(env.get(NAME).map(String::as_str), want);
    // A chat.
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let mgr = Arc::new(SessionManager::default());
        mgr.runtime.lock().unwrap().claude_bin = Some(test_bins::fake_claude());
        let cwd = tmp.path().join("work");
        std::fs::create_dir(&cwd).unwrap();
        let opts = SessionOptions {
            cwd: Some(cwd.display().to_string()),
            ..Default::default()
        };
        let s = mgr.create(opts).await.expect("the chat starts");
        assert_eq!(s.status(), TurnStatus::Idle);
        for _ in 0..500 {
            if std::fs::read_to_string(&log).is_ok_and(|t| !t.is_empty()) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        mgr.remove(&s.id).await;
    });
    let seen = std::fs::read_to_string(&log).unwrap();
    let seen: Value = serde_json::from_str(seen.lines().next().unwrap()).unwrap();
    assert_eq!(seen[NAME].as_str(), want);
}
