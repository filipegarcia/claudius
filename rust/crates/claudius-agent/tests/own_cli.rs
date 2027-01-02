//! The `claude` a launcher ships next to itself (`binary::set_own_cli`, the
//! native app's bundle) starts as the SDK's own: a resumed session reads the
//! `initialize` request before its conversation (GF91). A test binary of its
//! own, since the path is set once per process.
#![cfg(unix)]

#[path = "support/test_bins.rs"]
mod test_bins;

use std::path::PathBuf;

use claudius_agent::{Options, Query, binary};
use serde_json::Value;

/// The argv of a resumed session's CLI.
async fn resumed(chosen: Option<PathBuf>) -> Vec<String> {
    let tmp = tempfile::tempdir().unwrap();
    let argv = tmp.path().join("argv.json");
    let options = Options {
        cwd: Some(tmp.path().to_owned()),
        path_to_claude_code_executable: chosen,
        resume: Some("11111111-1111-4111-8111-111111111111".into()),
        env: Some(
            [("FAKE_CLAUDE_ARGV".to_owned(), argv.display().to_string())]
                .into_iter()
                .collect(),
        ),
        ..Default::default()
    };
    let query = Query::spawn(options).await.unwrap();
    query.handle().initialization_result().await.unwrap();
    query.handle().close().await;
    serde_json::from_str::<Value>(&std::fs::read_to_string(argv).unwrap())
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_resume_on_the_launchers_own_cli_awaits_initialize() {
    let fake = test_bins::private_copy(env!("CARGO_BIN_EXE_claudius-fake-claude"));
    assert!(binary::set_own_cli(&fake));
    assert_eq!(binary::locate(), Some(fake.clone()));
    let awaits = |argv: Vec<String>| argv.iter().any(|a| a == "--await-initialize");
    assert!(awaits(resumed(None).await));
    // The user's choice is a path of its own, also when it is the same file.
    assert!(!awaits(resumed(Some(fake)).await));
}
