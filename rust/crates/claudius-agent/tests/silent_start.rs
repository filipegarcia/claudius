//! A CLI start in a folder that doesn't answer (GF937): it ends with an
//! error of its own, and starts in other folders don't wait for it. The
//! folder is held by `claudius_agent::folder::test_hang`, which only debug
//! builds have.
#![cfg(all(unix, debug_assertions))]

#[path = "support/test_bins.rs"]
mod test_bins;

use std::path::{Path, PathBuf};
use std::time::Duration;

use claudius_agent::{Options, Query};

/// Far past anything a working start takes, also on a loaded machine.
const DEADLINE: Duration = Duration::from_secs(60);

fn options(cwd: &Path) -> Options {
    Options {
        cwd: Some(cwd.to_owned()),
        path_to_claude_code_executable: Some(test_bins::private_copy(env!(
            "CARGO_BIN_EXE_claudius-fake-claude"
        ))),
        ..Default::default()
    }
}

/// Lets the held calls go when the test ends, however it ends.
struct Release(PathBuf);

impl Drop for Release {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_in_a_silent_folder_holds_up_no_other() {
    let tmp = tempfile::tempdir().unwrap();
    let (silent, fine) = (tmp.path().join("silent"), tmp.path().join("fine"));
    std::fs::create_dir_all(&silent).unwrap();
    std::fs::create_dir_all(&fine).unwrap();
    let hang = tmp.path().join("hang");
    let asked = tmp.path().join("hang.asked");
    // SAFETY: the only test of this process, before it starts a thread that
    // reads the environment.
    unsafe { std::env::set_var("CLAUDIUS_TEST_HANG", &hang) };
    let hold = |limit_ms: u64| {
        let text = format!("limit_ms={limit_ms}\n{}\n", silent.display());
        std::fs::write(tmp.path().join("hang.new"), text).unwrap();
        std::fs::rename(tmp.path().join("hang.new"), &hang).unwrap();
        Release(hang.clone())
    };

    // One start stuck in its folder, with a limit past the test's end.
    let held = hold(600_000);
    let stuck = tokio::spawn(Query::spawn(options(&silent)));
    let begun = async {
        while !asked.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(DEADLINE, begun).await.expect("asked");
    let other = tokio::time::timeout(DEADLINE, Query::spawn(options(&fine)))
        .await
        .expect("a start in another folder waited for the silent one")
        .unwrap();
    assert!(!stuck.is_finished());
    other.handle().close().await;

    // It goes on once the folder answers.
    drop(held);
    let q = tokio::time::timeout(DEADLINE, stuck).await;
    q.expect("the held start")
        .unwrap()
        .unwrap()
        .handle()
        .close()
        .await;

    // Past its limit a start fails like any other the system refuses.
    let _held = hold(100);
    let failed = tokio::time::timeout(DEADLINE, Query::spawn(options(&silent)))
        .await
        .expect("a start past its limit");
    let Err(e) = failed else {
        panic!("started in a folder that doesn't answer");
    };
    assert_eq!(e.to_string(), "spawn ETIMEDOUT");
}
