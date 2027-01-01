//! An update of a source checkout that somebody works in: the local edits
//! come back, or the status names where they are (GF251, GF650, GF962).
//!
//! SAFETY: every update runs on a clone under the test's temp dir, with its
//! own HOME and git config, a fake `bun`, a fake `claude` and a fake
//! `bin/claudiusd`. The remote is a folder beside it.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use common::{free_port, http, server_bin, wait_healthy};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(60);

struct World {
    dir: PathBuf,
    env: Vec<(String, String)>,
    server: Option<(Child, u16)>,
    _tmp: tempfile::TempDir,
}

impl Drop for World {
    fn drop(&mut self) {
        self.stop();
    }
}

impl World {
    /// An install one commit behind upstream, in a foreground (no daemon) run.
    fn new() -> World {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let s = |p: &str| dir.join(p).to_string_lossy().into_owned();
        let real_git = Command::new("/bin/sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap();
        let real_git = String::from_utf8(real_git.stdout).unwrap();
        let env = [
            ("PATH", std::env::var("PATH").unwrap()),
            ("HOME", s("home")),
            ("CLAUDIUS_STATE_HOME", s("home")),
            ("CLAUDE_CONFIG_DIR", s("config")),
            ("CLAUDIUS_INSTALL_ROOT", s("install")),
            ("CLAUDIUS_UPDATER_DISABLED", "1".into()),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
            ("GIT_CEILING_DIRECTORIES", s("")),
            ("GIT_AUTHOR_NAME", "t".into()),
            ("GIT_AUTHOR_EMAIL", "t@example.com".into()),
            ("GIT_COMMITTER_NAME", "t".into()),
            ("GIT_COMMITTER_EMAIL", "t@example.com".into()),
            ("REAL_GIT", real_git.trim().to_owned()),
            ("W", s("")),
            (
                "FAKE_CLI",
                common::fake_bin().to_string_lossy().into_owned(),
            ),
            ("FAKE_CLAUDE_SCRIPT", s("claude-script.json")),
            ("FAKE_CLAUDE_LOG", s("claude-stdin.log")),
        ]
        .map(|(k, v)| (k.to_owned(), v))
        .to_vec();
        let w = World {
            dir,
            env,
            server: None,
            _tmp: tmp,
        };
        for d in ["home", "config"] {
            std::fs::create_dir_all(w.dir.join(d)).unwrap();
        }
        w.git(".", &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        w.git(".", &["init", "-q", "-b", "main", "seed"]);
        w.write("seed/.gitignore", ".claudius/\n.next/\nbin/\n");
        w.write("seed/mine.txt", "one\ntwo\nthree\nfour\nfive\nsix\nseven\n");
        w.write("seed/gone.txt", "gone\n");
        w.git("seed", &["remote", "add", "origin", "../remote.git"]);
        w.push("upstream.txt", "1\n");
        w.git(".", &["clone", "-q", "remote.git", "install"]);
        w.push("upstream.txt", "2\n");
        // `git.sh`, `bun.sh` and `claude.sh` may do something first.
        w.script(
            "home/.bun/bin/git",
            "[ -e \"$W/git.sh\" ] && . \"$W/git.sh\"\nexec \"$REAL_GIT\" \"$@\"",
        );
        w.script(
            "home/.bun/bin/bun",
            "echo \"bun $*\" >> \"$W/calls\"\n[ -e \"$W/bun.sh\" ] && . \"$W/bun.sh\"\nexit 0",
        );
        w.script(
            "claude",
            "[ -e \"$W/claude.sh\" ] && . \"$W/claude.sh\"\nexec \"$FAKE_CLI\" \"$@\"",
        );
        w
    }

    fn write(&self, rel: &str, text: impl AsRef<[u8]>) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.dir.join(rel)).unwrap_or_else(|e| format!("<{e}>"))
    }

    fn script(&self, rel: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        self.write(rel, format!("#!/bin/sh\n{body}\n"));
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.dir.join(rel), mode).unwrap();
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>, cwd: &Path) -> Command {
        let mut c = Command::new(program);
        c.current_dir(cwd)
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)));
        c
    }

    fn git(&self, cwd: &str, args: &[&str]) -> String {
        let mut c = self.command("git", &self.dir.join(cwd));
        let out = c.args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn push(&self, file: &str, text: impl AsRef<[u8]>) {
        self.write(&format!("seed/{file}"), text);
        self.git("seed", &["add", "-A"]);
        self.git("seed", &["commit", "-q", "-m", "up"]);
        self.git("seed", &["push", "-q", "origin", "main"]);
    }

    fn mode(&self, mode: &str) {
        let v = json!({ "mode": mode }).to_string();
        self.write("home/.claude/.claudius/updater.json", v);
    }

    /// The local edits as git sees them.
    fn edits(&self) -> [String; 3] {
        let git = |args: &[&str]| self.git("install", args);
        [
            git(&["diff", "--cached"]),
            git(&["diff"]),
            git(&["status", "--porcelain", "-uall"]),
        ]
    }

    fn stash(&self) -> String {
        self.git("install", &["stash", "list", "--format=%H %gs"])
    }

    fn calls(&self) -> String {
        let text = self.read("calls");
        let _ = std::fs::remove_file(self.dir.join("calls"));
        text
    }

    fn port(&mut self) -> u16 {
        if let Some((_, port)) = &self.server {
            return *port;
        }
        let port = free_port();
        let mut child = self
            .command(server_bin(), &self.dir.join("install"))
            .args(["--port", &port.to_string(), "--no-next", "--no-scheduler"])
            .arg("--claude-bin")
            .arg(self.dir.join("claude"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        wait_healthy(&mut child, port, WAIT);
        self.server = Some((child, port));
        port
    }

    fn stop(&mut self) {
        if let Some((mut child, _)) = self.server.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn ask(&mut self, method: &str, path: &str) -> Value {
        let (status, body) = http(self.port(), method, &format!("/api/updater/{path}"), "{}");
        assert_eq!(status, 200, "{path}: {body}");
        serde_json::from_str(&body).unwrap()
    }

    fn apply(&mut self) -> Value {
        self.ask("POST", "apply")
    }

    fn state(&mut self) -> Value {
        self.ask("GET", "status")["state"].clone()
    }

    /// Nothing is left to be done.
    fn assert_done(&mut self) {
        let state = self.state();
        for key in ["lastError", "recovery", "conflicts"] {
            assert_eq!(state.get(key), None, "{state}");
        }
        assert_eq!(self.read("install/upstream.txt"), "2\n");
    }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// Staged, half staged, deleted, new, and a repository inside this one.
fn make_edits(w: &World) {
    let mine = |a: &str, b: &str| format!("{a}\ntwo\nthree\nfour\nfive\nsix\n{b}\n");
    w.write("install/mine.txt", mine("ONE", "seven"));
    w.git("install", &["add", "mine.txt"]);
    w.write("install/mine.txt", mine("ONE", "SEVEN"));
    std::fs::remove_file(w.dir.join("install/gone.txt")).unwrap();
    w.write("install/new folder/n\u{e9}w.txt", "new\n");
    w.git("install", &["init", "-q", "-b", "main", "inner"]);
    w.write("install/inner/a.txt", "a\n");
    w.git("install/inner", &["add", "a.txt"]);
    w.git("install/inner", &["commit", "-q", "-m", "inner"]);
}

#[test]
fn every_edit_comes_back_and_other_stashes_are_left_alone() {
    let mut w = World::new();
    w.write("install/mine.txt", "an older edit\n");
    w.git(
        "install",
        &["stash", "push", "-m", "claudius-updater-stash"],
    );
    w.write("install/mine.txt", "another session's\n");
    w.git("install", &["stash", "push", "-m", "another session"]);
    let theirs = w.stash();
    let (newest, _) = theirs.split_once(' ').unwrap();
    w.git("install", &["stash", "drop", "-q"]);
    make_edits(&w);
    // The other session's entry comes while the update pulls, on top.
    w.write(
        "git.sh",
        format!("[ \"$1\" = pull ] && \"$REAL_GIT\" stash store -m 'On main: another session' {newest}\n"),
    );
    let before = w.edits();
    let done = w.apply();
    assert_eq!(done["kind"], "applied", "{done}");
    assert_eq!(done["strategy"], "stash-ff");
    assert_eq!(w.edits(), before);
    assert_eq!(w.stash(), theirs);
    assert_eq!(w.calls().lines().count(), 2);
    w.assert_done();
}

#[test]
fn edits_that_cant_come_back_are_named_until_they_are() {
    let mut w = World::new();
    make_edits(&w);
    let before = w.edits();
    w.write(
        "git.sh",
        "[ \"$1 $2\" = 'stash apply' ] && { echo 'fatal: no' >&2; exit 128; }\n",
    );
    let failed = w.apply();
    assert_eq!(failed["kind"], "error", "{failed}");
    let stash = w.stash();
    let (sha, _) = stash.split_once(' ').expect("the entry is kept");
    assert!(text(&failed["message"]).contains(&sha[..12]), "{failed}");
    // A check finds nothing to pull, and a restart knows nothing.
    assert_eq!(w.ask("POST", "check")["kind"], "up-to-date");
    w.stop();
    let state = w.state();
    let error = text(&state["lastError"]);
    assert!(
        error.starts_with("merge: ") && error.contains(&sha[..12]),
        "{state}"
    );
    assert_eq!(w.apply()["kind"], "error");
    assert_eq!(w.stash(), stash);
    assert_eq!(w.calls(), "<No such file or directory (os error 2)>");

    std::fs::remove_file(w.dir.join("git.sh")).unwrap();
    let done = w.apply();
    assert_eq!(done["kind"], "applied", "{done}");
    assert_eq!(w.edits(), before);
    assert_eq!(w.stash(), "");
    assert_eq!(w.calls().lines().count(), 2);
    w.assert_done();
}

#[test]
fn a_stash_that_was_ended_is_not_taken_for_none() {
    let mut w = World::new();
    make_edits(&w);
    let before = w.edits();
    w.write(
        "git.sh",
        "[ \"$1 $2\" = 'stash push' ] && { \"$REAL_GIT\" \"$@\"; kill -TERM $$; }\n",
    );
    let failed = w.apply();
    assert_eq!(failed["kind"], "error", "{failed}");
    assert_eq!(w.edits(), before);
    assert_eq!(w.stash(), "");
    assert_eq!(w.read("install/upstream.txt"), "1\n", "it went on");
}

/// GA135: aborting or stashing a merge that isn't committed loses it.
#[test]
fn a_failed_stash_or_an_open_merge_changes_nothing() {
    let mut w = World::new();
    w.write("install/mine.txt", "mine\n");
    w.write(
        "git.sh",
        "[ \"$1 $2\" = 'stash push' ] && { echo no >&2; exit 1; }\n",
    );
    let before = w.edits();
    assert_eq!(w.apply()["kind"], "error");
    assert_eq!(w.edits(), before);
    std::fs::remove_file(w.dir.join("git.sh")).unwrap();
    let head = w.git("install", &["rev-parse", "HEAD"]);
    w.write("install/.git/MERGE_HEAD", &head);
    let refused = w.apply();
    assert!(
        text(&refused["message"]).contains("merge is in progress"),
        "{refused}"
    );
    assert_eq!(w.edits(), before);
    assert_eq!(w.stash(), "");
    assert_eq!(w.read("install/.git/MERGE_HEAD"), head);
    assert_eq!(w.read("install/upstream.txt"), "1\n");
}

#[test]
fn a_file_that_both_added_gets_markers() {
    let mut w = World::new();
    w.mode("ff-only");
    w.push("added.txt", "theirs\n");
    w.write("install/added.txt", "mine\n");
    w.write("install/other.txt", "other\n");
    let left = w.apply();
    assert_eq!(left["kind"], "conflicts", "{left}");
    let both = w.read("install/added.txt");
    assert!(both.contains("theirs\n") && both.contains("mine\n") && both.contains("<<<<<<<"));
    assert_eq!(w.read("install/other.txt"), "other\n");
    let sha = w.stash();
    let sha = sha.split_once(' ').unwrap().0;
    let state = w.state();
    assert!(text(&state["conflicts"]["detail"]).contains(sha), "{state}");

    // Resolved by hand: no update puts the old text back.
    w.write("install/added.txt", "both\n");
    assert_eq!(w.apply()["kind"], "applied");
    assert_eq!(w.read("install/added.txt"), "both\n");
    assert_eq!(w.stash(), "");
    w.assert_done();
}

#[test]
fn a_binary_file_that_both_added_stays_in_the_stash() {
    let mut w = World::new();
    w.push("pic.bin", b"theirs\0\x01");
    w.write("install/pic.bin", b"mine\0\x02");
    w.write("install/mine.txt", "mine\n");
    let kept = w.apply();
    assert_eq!(kept["kind"], "error", "{kept}");
    assert!(text(&kept["message"]).contains("^3:pic.bin"), "{kept}");
    assert_eq!(w.read("install/mine.txt"), "mine\n");
    assert_ne!(w.stash(), "");
    assert_eq!(w.apply()["kind"], "error");
    // The user has it, and drops the entry.
    w.git("install", &["stash", "drop", "-q"]);
    assert_eq!(w.apply()["kind"], "applied");
    assert_eq!(w.read("install/mine.txt"), "mine\n");
    w.assert_done();
}

/// GA159: line endings can make git show a file as changed for ever.
#[test]
fn a_file_that_always_shows_as_changed_doesnt_hide_the_stash() {
    let mut w = World::new();
    w.write("seed/crlf.txt", "a\r\nb\r\n");
    w.push("crlf2.txt", "x\n");
    w.push(".gitattributes", "crlf.txt text\n");
    w.git("install", &["pull", "-q", "--ff-only"]);
    w.push("upstream.txt", "3\n");
    w.push("upstream.txt", "2\n");
    w.write("install/crlf.txt", "a\r\nb\r\n");
    w.write("install/mine.txt", "mine\n");
    assert!(w.edits()[2].contains(" M crlf.txt"), "{:?}", w.edits());
    let done = w.apply();
    assert_eq!(done["kind"], "applied", "{done}");
    assert_eq!(w.read("install/mine.txt"), "mine\n");
    assert_eq!(w.stash(), "");
}

/// A local commit too: Claude merges (GF962).
fn diverged(claude: &str, says: &str) -> World {
    let w = World::new();
    w.write("install/local.txt", "local\n");
    w.git("install", &["add", "local.txt"]);
    w.git("install", &["commit", "-q", "-m", "local"]);
    make_edits(&w);
    w.write("claude.sh", claude);
    let turn = json!({"match": "", "steps": [{"$text": says}]});
    w.write("claude-script.json", json!({"turns": [turn]}).to_string());
    w
}

const MERGE: &str = "\"$REAL_GIT\" merge -q --no-edit origin/main >/dev/null 2>&1\n";

#[test]
fn claude_merges_without_the_edits_and_they_come_back() {
    let mut w = diverged(MERGE, "MERGE_OK");
    let before = w.edits();
    let done = w.apply();
    assert_eq!(done["kind"], "applied", "{done}");
    assert_eq!(done["strategy"], "cc-merge");
    assert_eq!(w.edits(), before);
    assert_eq!(w.stash(), "");
    let asked = w.read("claude-stdin.log");
    for never in ["stash push", "stash pop", "claudius-updater-stash"] {
        assert!(!asked.contains(never), "{asked}");
    }
    w.assert_done();
}

#[test]
fn a_claude_that_is_cut_off_leaves_the_edits() {
    // Upstream changed the same file as the local commit: a merge half done.
    let half = "\"$REAL_GIT\" merge -q --no-edit --no-commit origin/main >/dev/null 2>&1\nexit 3\n";
    let mut w = diverged(half, "");
    let before = w.edits();
    let failed = w.apply();
    assert_eq!(failed["kind"], "error", "{failed}");
    assert_eq!(w.edits(), before);
    assert_eq!(w.stash(), "");
    assert_eq!(w.read("install/upstream.txt"), "1\n");
}

/// GF405: until it is built, a check or a restart doesn't hide it.
#[test]
fn a_failed_build_stays_visible() {
    let mut w = World::new();
    w.write(
        "bun.sh",
        "[ \"$1\" = run ] && { echo broken >&2; exit 1; }\n",
    );
    let failed = w.apply();
    assert_eq!(failed["kind"], "error", "{failed}");
    let expect = |w: &mut World| {
        let state = w.state();
        assert_eq!(state["recovery"]["phase"], "build", "{state}");
        assert!(text(&state["lastError"]).starts_with("build: "), "{state}");
    };
    expect(&mut w);
    assert_eq!(w.ask("POST", "check")["kind"], "up-to-date");
    expect(&mut w);
    // The TS server drops what it had at its next start.
    w.stop();
    w.mode("cc-merge");
    expect(&mut w);
    // The user's own commit doesn't build it.
    w.git("install", &["commit", "-q", "--allow-empty", "-m", "mine"]);
    expect(&mut w);
    w.write("bun.sh", "");
    assert_eq!(w.apply()["kind"], "applied");
    w.assert_done();
}

/// Edits that are back stay when others can't come back.
#[test]
fn a_merge_that_keeps_some_edits_aside_loses_none() {
    let mut w = diverged(MERGE, "MERGE_OK");
    w.push("pic.bin", b"theirs\0\x01");
    w.write("install/pic.bin", b"mine\0\x02");
    let mine = w.read("install/mine.txt");
    let kept = w.apply();
    assert_eq!(kept["kind"], "error", "{kept}");
    assert!(text(&kept["message"]).contains("^3:pic.bin"), "{kept}");
    assert_eq!(w.read("install/mine.txt"), mine);
    assert_eq!(w.read("install/new folder/n\u{e9}w.txt"), "new\n");
    assert_eq!(w.read("install/upstream.txt"), "2\n");
    let place = "stash@{0}^3:pic.bin";
    assert_eq!(w.git("install", &["show", place]), "mine\0\u{2}");
}

/// GF443: update, publish, revert, sync, delete and app build take turns.
#[test]
fn the_checkout_takes_one_change_at_a_time() {
    let mut w = World::new();
    let base = "home/.claude/.claudius/customizations";
    let cust = json!({"id": "cust_a", "name": "a"});
    let index = json!({"version": 1, "customizations": [cust], "publishes": []});
    w.write(&format!("{base}/index.json"), index.to_string());
    w.write(&format!("{base}/cust_a/src/a.txt"), "mine");
    let publish = |w: &mut World| {
        let port = w.port();
        http(port, "POST", "/api/customizations/cust_a/publish", "{}")
    };
    // The app build waits for `gate`.
    w.write("install/electron-builder.yml", "");
    w.write("install/scripts/build-app-local.mjs", "");
    let gate = w.dir.join("gate");
    w.script(
        "tools/node",
        &format!("while [ ! -e '{}' ]; do sleep 0.1; done", gate.display()),
    );
    let tools = w.dir.join("tools");
    for (k, v) in &mut w.env {
        if k == "PATH" {
            *v = format!("{}:{v}", tools.display());
        }
    }
    let port = w.port();
    let build = "/api/customizations/cust_a/build-app";
    let (status, body) = http(port, "POST", build, "{}");
    assert_eq!(status, 200, "{body}");
    let skipped = w.apply();
    assert_eq!(skipped["kind"], "skipped", "{skipped}");
    assert!(
        text(&skipped["reason"]).contains("An app build"),
        "{skipped}"
    );
    let (status, body) = publish(&mut w);
    assert_eq!(status, 409, "{body}");
    assert!(body.contains("An app build"), "{body}");
    assert_eq!(w.read("install/upstream.txt"), "1\n");
    w.write("gate", "");
    common::wait_until("the build's end", WAIT, || {
        !http(port, "GET", build, "").1.contains("\"building\"")
    });

    // The update waits in `bun`; another server on the checkout sees it too.
    w.write(
        "bun.sh",
        "echo > \"$W/at-bun\"; while [ ! -e \"$W/gate2\" ]; do sleep 0.1; done\n",
    );
    let update = std::thread::spawn(move || http(port, "POST", "/api/updater/apply", "{}"));
    let at_bun = w.dir.join("at-bun");
    common::wait_until("the install", WAIT, || at_bun.exists());
    let (status, body) = publish(&mut w);
    assert_eq!(status, 409, "{body}");
    assert!(body.contains("An update"), "{body}");
    let first = w.server.take();
    let (status, body) = publish(&mut w);
    assert_eq!(status, 409, "{body}");
    assert!(body.contains("another Claudius process"), "{body}");
    w.write("gate2", "");
    let (_, body) = update.join().unwrap();
    assert!(body.contains("\"applied\""), "{body}");
    w.stop();
    w.server = first;
}

/// GF1063: a `bun` that hangs, with a child that ignores SIGTERM, ends at a
/// stop or at its limit, and the next run works.
#[test]
fn a_hanging_step_can_be_stopped_and_has_a_limit() {
    let mut w = World::new();
    w.write(
        "bun.sh",
        "sh -c 'trap \"\" TERM; echo $$ > \"$W/kid\"; while :; do sleep 1; done' &\nwait\n",
    );
    let kid = w.dir.join("kid");
    let gone = |kid: &Path| {
        let pid = common::read_pid(kid).unwrap();
        common::wait_until("its child's end", WAIT, || !common::process_alive(pid));
        std::fs::remove_file(kid).unwrap();
    };
    let port = w.port();
    let none = http(port, "DELETE", "/api/updater/apply", "");
    assert_eq!(none, (200, r#"{"stopped":false}"#.to_owned()));
    let update = std::thread::spawn(move || http(port, "POST", "/api/updater/apply", "{}"));
    common::wait_until("the install", WAIT, || common::read_pid(&kid).is_some());
    let (_, body) = http(port, "DELETE", "/api/updater/apply", "");
    assert_eq!(body, r#"{"stopped":true}"#);
    let (_, body) = update.join().unwrap();
    assert!(
        body.contains("stopped by you") && body.contains("install"),
        "{body}"
    );
    gone(&kid);
    assert!(text(&w.state()["lastError"]).contains("stopped by you"));

    w.stop();
    let limit = ("CLAUDIUS_UPDATER_LIMIT_MS".to_owned(), "1500".to_owned());
    w.env.push(limit);
    let late = w.apply();
    assert!(text(&late["message"]).contains("ended after"), "{late}");
    gone(&kid);
    w.stop();
    w.env.pop();
    w.write("bun.sh", "");
    assert_eq!(w.apply()["kind"], "applied");
    w.assert_done();
}

/// GF404: `next build` empties `.next` first; a failed one doesn't leave it so.
#[test]
fn a_failed_build_leaves_the_old_one() {
    let mut w = World::new();
    for (file, text) in [
        ("prerender-manifest.json", "old"),
        ("server/app/page.js", "old page"),
        ("cache/big", "cache"),
    ] {
        w.write(&format!("install/.next/{file}"), text);
    }
    std::os::unix::fs::symlink("../gone", w.dir.join("install/.next/link")).unwrap();
    let build = "[ \"$1\" = run ] || exit 0\nrm -rf .next/server .next/prerender-manifest.json .next/link\nmkdir -p .next/server; echo new > .next/new.js\n";
    w.write("bun.sh", format!("{build}exit 1\n"));
    assert_eq!(w.apply()["kind"], "error");
    assert_eq!(w.read("install/.next/server/app/page.js"), "old page");
    assert_eq!(w.read("install/.next/prerender-manifest.json"), "old");
    let link = w.dir.join("install/.next/link");
    assert_eq!(std::fs::read_link(link).unwrap(), Path::new("../gone"));
    assert!(!w.dir.join("install/.next/new.js").exists());
    assert_eq!(w.read("install/.next/cache/big"), "cache");

    // One that was cut off: its copy goes back, but not over a newer build.
    w.write("bun.sh", "exit 1\n");
    let copy = "install/.claudius/updater/built-next";
    w.write(&format!("{copy}/prerender-manifest.json"), "older");
    assert_eq!(w.apply()["kind"], "error");
    assert_eq!(w.read("install/.next/prerender-manifest.json"), "old");
    std::fs::remove_file(w.dir.join("install/.next/prerender-manifest.json")).unwrap();
    w.write(&format!("{copy}/prerender-manifest.json"), "older");
    assert_eq!(w.apply()["kind"], "error");
    assert_eq!(w.read("install/.next/prerender-manifest.json"), "older");

    w.write("bun.sh", build);
    assert_eq!(w.apply()["kind"], "applied");
    assert_eq!(w.read("install/.next/new.js"), "new\n");
    assert!(!w.dir.join("install/.next/server/app").exists());
    assert!(!w.dir.join("install/.claudius/updater/built-next").exists());
}

/// GF406: the restart stops no chat at work, also not one that began during
/// the build.
#[test]
fn an_update_waits_for_chats_at_work() {
    let mut w = World::new();
    w.write("install/.claudius/claudius.pid", "4242\n");
    w.script(
        "install/bin/claudiusd",
        "echo \"claudiusd $*\" >> \"$W/calls\"",
    );
    w.write("install/.next/prerender-manifest.json", "old");
    let turn = |file: &str| json!({"steps": [{"$wait_file": file}, {"$text": "done"}]});
    let turns = [turn(".claudius/go1"), turn(".claudius/go2")];
    w.write("claude-script.json", json!({"turns": turns}).to_string());
    w.write(
        "bun.sh",
        "[ \"$1\" = run ] || exit 0\necho new > .next/prerender-manifest.json; echo > \"$W/at-bun\"; while [ ! -e \"$W/gate\" ]; do sleep 0.1; done\n",
    );
    let port = w.port();
    let cwd = json!({"cwd": w.dir.join("install")}).to_string();
    let (status, body) = http(port, "POST", "/api/sessions", &cwd);
    assert_eq!(status, 200, "{body}");
    let id: Value = serde_json::from_str(&body).unwrap();
    let chat = format!("/api/sessions/{}", text(&id["id"]));
    let say = || {
        let (status, body) = http(port, "POST", &format!("{chat}/input"), r#"{"text":"hi"}"#);
        assert_eq!(status, 200, "{body}");
    };
    let apply = || {
        let (_, body) = http(port, "POST", "/api/updater/apply", "{}");
        serde_json::from_str::<Value>(&body).unwrap()
    };
    // Until the first turn has ended.
    let after_the_turn = || {
        let mut got = Value::Null;
        common::wait_until("an update that starts", WAIT, || {
            got = apply();
            got["kind"] != "skipped"
        });
        got
    };
    say();
    let skipped = apply();
    assert_eq!(skipped["kind"], "skipped", "{skipped}");
    assert!(text(&skipped["reason"]).starts_with("1 chat is still at work"));
    assert_eq!(w.read("install/upstream.txt"), "1\n");

    w.write("install/.claudius/go1", "");
    // A `!` command counts too.
    let command =
        json!({"command": "echo > ../at-bang; while [ ! -e ../bang ]; do sleep 0.1; done"});
    std::thread::scope(|s| {
        let bang = s.spawn(|| http(port, "POST", &format!("{chat}/bash"), &command.to_string()));
        let at_bang = w.dir.join("at-bang");
        common::wait_until("the command", WAIT, || at_bang.exists());
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(apply()["kind"], "skipped");
        w.write("bang", "");
        let (status, body) = bang.join().unwrap();
        assert_eq!(status, 200, "{body}");
    });
    let late = std::thread::scope(|s| {
        let update = s.spawn(after_the_turn);
        let at_bun = w.dir.join("at-bun");
        common::wait_until("the build", WAIT, || at_bun.exists());
        say();
        w.write("gate", "");
        update.join().unwrap()
    });
    assert_eq!(late["kind"], "error", "{late}");
    assert!(
        text(&late["message"]).contains("1 chat is still at work"),
        "{late}"
    );
    assert_eq!(w.read("install/.next/prerender-manifest.json"), "old");
    assert!(!w.calls().contains("claudiusd"));
    assert_eq!(w.state()["recovery"]["phase"], "build");

    w.write("install/.claudius/go2", "");
    // The scheduler ends it, without a click.
    w.stop();
    for (k, v) in &mut w.env {
        if k == "CLAUDIUS_UPDATER_DISABLED" {
            *v = "0".into();
        }
    }
    w.env.push(("CLAUDIUS_BOOT_TASKS".into(), "1".into()));
    w.port();
    let calls = w.dir.join("calls");
    common::wait_until("the restart", WAIT, || {
        // Or it stays as a zombie, which the restarter waits for.
        let _ = w.server.as_mut().unwrap().0.try_wait();
        std::fs::read_to_string(&calls).is_ok_and(|c| c.contains("claudiusd up"))
    });
}

/// A conflict in one file, and then no way to write the new ones: they are
/// not forgotten.
#[test]
fn untracked_files_come_back_after_a_conflict_too() {
    let mut w = World::new();
    w.mode("ff-only");
    w.push("mine.txt", "theirs\n");
    w.write("install/mine.txt", "mine\n");
    w.write("install/new.txt", "new\n");
    w.write(
        "git.sh",
        "[ \"$1\" = read-tree ] && { echo no >&2; exit 1; }\n",
    );
    assert_eq!(w.apply()["kind"], "error");
    let sha = w.stash();
    let sha = &sha.split_once(' ').unwrap().0[..12];
    assert!(w.read("install/mine.txt").contains("<<<<<<<"));
    w.write("install/mine.txt", "both\n");
    w.git("install", &["reset", "-q"]);
    assert_eq!(w.apply()["kind"], "error");
    assert!(text(&w.state()["lastError"]).contains(sha));
    std::fs::remove_file(w.dir.join("git.sh")).unwrap();
    assert_eq!(w.apply()["kind"], "applied");
    assert_eq!(w.read("install/new.txt"), "new\n");
    assert_eq!(w.read("install/mine.txt"), "both\n");
    assert_eq!(w.stash(), "");
    w.assert_done();
}

/// GF1063: a tool that Claude runs ends with it, before the edits come back.
#[test]
fn a_stopped_claude_leaves_nothing_running() {
    let claude = "sh -c 'echo $$ > \"$W/kid\"; while :; do sleep 1; done' &\n";
    let mut w = diverged(claude, "");
    let turn = json!({"steps": [{"$wait_file": "never"}]});
    w.write("claude-script.json", json!({"turns": [turn]}).to_string());
    let before = w.edits();
    let port = w.port();
    let update = std::thread::spawn(move || http(port, "POST", "/api/updater/apply", "{}"));
    let kid = w.dir.join("kid");
    common::wait_until("Claude", WAIT, || common::read_pid(&kid).is_some());
    http(port, "DELETE", "/api/updater/apply", "");
    let (_, body) = update.join().unwrap();
    assert!(body.contains("stopped by you"), "{body}");
    assert!(!common::process_alive(common::read_pid(&kid).unwrap()));
    assert_eq!(w.edits(), before);
    assert_eq!(w.stash(), "");
}
