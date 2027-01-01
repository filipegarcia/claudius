//! How a `!sudo` command gets its password (`plan_bash_command`), on a real
//! `/bin/bash` with a stand-in `sudo` first on PATH. The system's own sudo
//! is never run.
#![cfg(unix)]

use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Command, Stdio};

use claudius_core::bash_mode::{BashPlan, plan_bash_command};
use serde_json::json;

const PASSWORD: &str = "it's \"$x\" hunter2";

/// Logs its arguments; `-v` does `login`, and any other use runs the command.
fn stand_in(dir: &Path, login: &str) {
    let log = dir.join("log");
    let sudo = dir.join("sudo");
    let text = format!(
        "#!/bin/sh\necho \"$*\" >>'{}'\ncase \"$*\" in\n*-v) {login} ;;\n-n*) shift; exec \"$@\" ;;\n*) exit 9 ;;\nesac\n",
        log.display()
    );
    std::fs::write(&sudo, text).unwrap();
    std::fs::set_permissions(&sudo, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// What the shell prints for `command`, then the line that follows it.
fn run(dir: &Path, before: &str, command: &str) -> (String, String) {
    let plan = plan_bash_command(command, Some(PASSWORD), &json!("a-b")).unwrap();
    let BashPlan::Run(text) = plan else {
        panic!("{plan:?}");
    };
    let mut shell = Command::new("/bin/bash")
        .args(["--norc", "--noprofile"])
        .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = format!("{before}\n{text}\necho \"end $? $kept\"\n");
    let mut stdin = shell.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let out = shell.wait_with_output().unwrap();
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
    (text(out.stdout), text(out.stderr))
}

/// One that reads the password, and one that doesn't ask for it.
const LOGINS: [&str; 2] = ["IFS= read -r p; printf %s \"$p\" >got", "exit 0"];

#[test]
fn only_sudo_reads_the_password() {
    for login in LOGINS {
        let tmp = tempfile::tempdir().unwrap();
        stand_in(tmp.path(), login);
        for (command, want) in [
            ("sudo cat", "end 0 \n"),
            ("sudo cat; cat", "end 0 \n"),
            ("sudo cat | cat", "end 0 \n"),
            ("sudo cat <<E\nhi\nE", "hi\nend 0 \n"),
            ("sudo echo a \\", "a\nend 0 \n"),
            ("sudo echo a # b", "a\nend 0 \n"),
            ("sudo false", "end 1 \n"),
            ("sudo true; kept=1", "end 0 1\n"),
            ("cat; echo sudo", "sudo\nend 0 \n"),
        ] {
            let got = run(tmp.path(), "", command);
            assert_eq!(got, (want.to_owned(), String::new()), "{command}: {login}");
        }
        let log = std::fs::read_to_string(tmp.path().join("log")).unwrap();
        assert!(log.starts_with("-S -p  -v\n-n cat\n"), "{log}");
        assert!(!log.contains("hunter2"), "{log}");
        if login == LOGINS[0] {
            let got = std::fs::read_to_string(tmp.path().join("got")).unwrap();
            assert_eq!(got, PASSWORD);
        }
    }
}

#[test]
fn a_refused_password_runs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    stand_in(
        tmp.path(),
        "echo 'sudo: 1 incorrect password attempt' >&2; exit 1",
    );
    let (out, err) = run(tmp.path(), "", "sudo touch ran; touch ran");
    assert_eq!(out, "end 1 \n");
    assert_eq!(err, "sudo: 1 incorrect password attempt\n");
    assert!(!tmp.path().join("ran").exists());
}

#[test]
fn a_shell_that_traces_its_commands_shows_no_password() {
    let tmp = tempfile::tempdir().unwrap();
    stand_in(tmp.path(), LOGINS[0]);
    let (out, err) = run(tmp.path(), "set -x; set -o pipefail", "sudo echo a");
    assert_eq!(out, "a\nend 0 \n");
    assert!(!err.contains("hunter2"), "{err}");
}
