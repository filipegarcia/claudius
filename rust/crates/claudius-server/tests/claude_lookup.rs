//! Which `claude` the server runs (GF90): the one of its own install, never
//! one from the folder a session, a commit message, a job or the server
//! itself was started in. The TS SDK resolves it from its own install only.
//!
//! The real binary runs from a throwaway install, with its cwd in a workspace
//! that holds a `claude` everywhere a lookup could stray to: `node_modules`
//! there and in the parent folder, `node_modules/.bin`, the folder itself,
//! and a `PATH` with that `.bin`, relative and empty entries. Every program
//! leaves a file per launch, named after the side it belongs to.
#![cfg(unix)]

mod common;

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use claudius_agent::binary;
use common::{Server, World, fake_bin, free_port, http, read_until, server_bin, wait_healthy};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(20);

struct Lab {
    world: World,
    root: PathBuf,
    launches: PathBuf,
}

impl Lab {
    fn new() -> Lab {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let project = root.join("repos/ws");
        let launches = root.join("launches");
        let (home, config) = (root.join("home"), root.join("config"));
        for d in [&project, &launches, &home, &config] {
            std::fs::create_dir_all(d).unwrap();
        }
        let lab = Lab {
            world: World {
                root: tmp,
                home,
                config,
                project: project.clone(),
            },
            root,
            launches,
        };
        for decoy in [
            binary::bundled_under(&project),
            binary::bundled_under(&lab.root.join("repos")),
            project.join("node_modules/.bin/claude"),
            project.join("claude"),
        ] {
            lab.program(&decoy, "workspace");
        }
        lab
    }

    /// The fake CLI at `path`, behind a script that records each launch and
    /// its arguments as a `side`'s.
    fn program(&self, path: &Path, side: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = format!(
            "#!/bin/sh\nprintf '%s' \"$*\" > '{}/{side}.'$$\nexec '{}' \"$@\"\n",
            self.launches.display(),
            fake_bin().display()
        );
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The server's own copy at `at` (under the lab's root).
    fn server_at(&self, at: &str) -> PathBuf {
        let exe = self.root.join(at);
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::copy(server_bin(), &exe).unwrap();
        exe
    }

    fn start(&self, exe: &Path, args: &[&str]) -> Server {
        let port = free_port();
        let ws = &self.world.project;
        let mut cmd = Command::new(exe);
        for (k, _) in std::env::vars_os() {
            let k = k.to_string_lossy();
            if k.starts_with("CLAUDE_") || k.starts_with("CLAUDIUS_") || k == "CLAUDECODE" {
                cmd.env_remove(&*k);
            }
        }
        cmd.args(["--port", &port.to_string(), "--no-next"])
            .args(args)
            .current_dir(ws)
            .env_remove("RUST_LOG")
            .env_remove("NODE_ENV")
            .env("HOME", &self.world.home)
            .env("CLAUDIUS_STATE_HOME", &self.world.home)
            .env("CLAUDE_CONFIG_DIR", &self.world.config)
            .env(
                "PATH",
                format!(
                    "{}/node_modules/.bin::.:node_modules/.bin:/usr/bin:/bin",
                    ws.display()
                ),
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut server = Server {
            child: cmd.spawn().unwrap(),
            port,
        };
        wait_healthy(&mut server.child, port, WAIT);
        server
    }

    /// The arguments of every launch of `side`'s program so far.
    fn launched(&self, side: &str) -> Vec<String> {
        std::fs::read_dir(&self.launches)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.file_stem().is_some_and(|s| s == side))
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect()
    }

    /// `what` ran the install's CLI at least once, and nothing has ever run
    /// a workspace's. The launches since the last call are forgotten.
    fn ran_own(&self, what: &str) -> Vec<String> {
        assert_eq!(self.launched("workspace"), Vec::<String>::new(), "{what}");
        let own = self.launched("install");
        assert!(!own.is_empty(), "{what} didn't run the install's claude");
        for e in std::fs::read_dir(&self.launches).unwrap() {
            std::fs::remove_file(e.unwrap().path()).unwrap();
        }
        own
    }

    fn ran_nothing(&self, what: &str) {
        for side in ["workspace", "install"] {
            assert_eq!(self.launched(side), Vec::<String>::new(), "{what}: {side}");
        }
    }

    /// A git repo with one change to describe.
    fn repo_with_a_change(&self) {
        let ws = &self.world.project;
        std::fs::write(ws.join("a.txt"), "one\n").unwrap();
        for args in [
            &["init", "-q"][..],
            &["add", "a.txt"],
            &["commit", "-qm", "one"],
        ] {
            let mut git = Command::new("git");
            for (k, _) in std::env::vars_os() {
                if k.to_string_lossy().starts_with("GIT_") {
                    git.env_remove(k);
                }
            }
            let st = git
                .args(args)
                .current_dir(ws)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .status();
            assert!(st.unwrap().success(), "git {args:?}");
        }
        std::fs::write(ws.join("a.txt"), "two\n").unwrap();
    }
}

fn post(server: &Server, path: &str, body: &Value) -> (u16, Value) {
    let (st, text) = http(server.port, "POST", path, &body.to_string());
    (st, serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn add_workspace(server: &Server, root: &Path) -> String {
    let (st, ws) = post(
        server,
        "/api/workspaces",
        &json!({"name": "ws", "rootPath": root}),
    );
    assert_eq!(st, 201, "{ws}");
    ws["id"].as_str().unwrap().to_owned()
}

/// Send a prompt in session `id` and wait for the CLI's answer.
fn prompt(server: &Server, id: &str) -> std::net::TcpStream {
    let mut sse = server.open_stream(id);
    let (st, body) = post(
        server,
        &format!("/api/sessions/{id}/input"),
        &json!({"text": "hello"}),
    );
    assert_eq!(st, 200, "{body}");
    let seen = read_until(&mut sse, "echo:hello", WAIT);
    let after = &seen[seen.find("echo:hello").unwrap()..];
    if !after.contains(r#""status":"idle""#) {
        read_until(&mut sse, r#""status":"idle""#, WAIT);
    }
    sse
}

fn commit_message(server: &Server, ws: &str) -> (u16, Value) {
    post(
        server,
        &format!("/api/workspaces/{ws}/git/commit-message"),
        &json!({"paths": ["a.txt"]}),
    )
}

/// A job in the workspace, run now to its end → its runs.
fn run_a_job(server: &Server, cwd: &Path) -> Value {
    let (st, job) = post(
        server,
        "/api/schedule",
        &json!({"name": "j", "cron": "0 0 29 2 *", "prompt": "hi", "cwd": cwd, "enabled": false}),
    );
    assert_eq!(st, 201, "{job}");
    let id = job["id"].as_str().unwrap();
    let (st, body) = post(server, &format!("/api/schedule/{id}/run-now"), &json!({}));
    assert_eq!(st, 202, "{body}");
    let (st, runs) = http(server.port, "GET", &format!("/api/schedule/{id}/runs"), "");
    assert_eq!(st, 200, "{runs}");
    serde_json::from_str(&runs).unwrap()
}

fn probe(server: &Server) -> Vec<Value> {
    let (st, body) = http(server.port, "GET", "/api/models/probe", "");
    assert_eq!(st, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    v["results"].as_array().unwrap().clone()
}

#[test]
fn every_caller_runs_the_installs_claude() {
    let lab = Lab::new();
    let exe = lab.server_at("install/bin/claudius");
    lab.program(&binary::bundled_under(&lab.root.join("install")), "install");
    lab.repo_with_a_change();
    let server = lab.start(&exe, &[]);
    let project = lab.world.project.clone();
    let ws = add_workspace(&server, &project);

    let id = server.create_session(&lab.world);
    let mut sse = prompt(&server, &id);
    lab.ran_own("a session");

    let (st, body) = post(&server, &format!("/api/sessions/{id}/recap"), &json!({}));
    assert_eq!(st, 202, "{body}");
    let seen = read_until(&mut sse, r#""type":"session_recap"#, WAIT);
    assert!(!seen.contains("session_recap_error"), "{seen}");
    lab.ran_own("a recap");

    // Resumed: still the SDK's own CLI, so launched the SDK's way for it.
    let old = "11111111-1111-4111-8111-111111111111";
    let dir =
        lab.world
            .home
            .join(".claude/projects")
            .join(claudius_core::paths::encode_project_dir(
                &project.display().to_string(),
            ));
    std::fs::create_dir_all(&dir).unwrap();
    let line = json!({"type": "user", "timestamp": "2026-01-01T00:00:00.000Z",
                      "message": {"role": "user", "content": "hi"}});
    std::fs::write(dir.join(format!("{old}.jsonl")), format!("{line}\n")).unwrap();
    let (st, body) = post(
        &server,
        "/api/sessions",
        &json!({"resume": old, "cwd": project}),
    );
    assert_eq!(st, 200, "{body}");
    drop(prompt(&server, old));
    let args = lab.ran_own("a resumed session");
    assert!(
        args.iter()
            .any(|a| a.contains(old) && a.contains("--await-initialize")),
        "{args:?}"
    );

    let (st, body) = commit_message(&server, &ws);
    assert_eq!(st, 200, "{body}");
    lab.ran_own("a commit message");

    let runs = run_a_job(&server, &project);
    assert_eq!(runs["runs"][0]["status"], "success", "{runs}");
    lab.ran_own("a scheduled job");

    let results = probe(&server);
    assert!(results.iter().all(|r| r["ok"] == true), "{results:?}");
    assert_eq!(lab.ran_own("the model probe").len(), results.len());
}

#[test]
fn without_an_own_claude_a_workspaces_is_not_used() {
    let lab = Lab::new();
    let exe = lab.server_at("install/bin/claudius");
    lab.repo_with_a_change();
    let server = lab.start(&exe, &[]);
    let ws = add_workspace(&server, &lab.world.project);
    let missing = format!(
        "Native CLI binary for {}-{} not found.",
        binary::node_platform(std::env::consts::OS),
        binary::node_arch(std::env::consts::ARCH)
    );

    let id = server.create_session(&lab.world);
    let mut sse = server.open_stream(&id);
    read_until(&mut sse, &missing, WAIT);

    let (st, body) = commit_message(&server, &ws);
    assert_eq!(st, 500, "{body}");
    assert!(body["error"].as_str().unwrap().contains(&missing), "{body}");

    let runs = run_a_job(&server, &lab.world.project);
    assert!(runs.to_string().contains(&missing), "{runs}");

    let results = probe(&server);
    assert!(!results.is_empty());
    for r in &results {
        assert!(r["error"].as_str().unwrap().contains(&missing), "{r}");
    }
    lab.ran_nothing("no claude installed");
}

/// The packaged Electron app's layout: the server in `Resources/bin`, the
/// CLI in `Resources/standalone/node_modules`, named by `--sdk-dir`.
#[test]
fn sdk_dir_and_symlinks_lead_to_the_install() {
    let lab = Lab::new();
    let exe = lab.server_at("app/Resources/bin/claudius");
    let standalone = lab.root.join("app/Resources/standalone");
    lab.program(&binary::bundled_under(&standalone), "install");
    let server = lab.start(&exe, &["--sdk-dir", standalone.to_str().unwrap()]);
    drop(prompt(&server, &server.create_session(&lab.world)));
    lab.ran_own("a session with --sdk-dir");
    drop(server);

    // Started through a link in the workspace: the install is where the
    // program really is.
    let exe = lab.server_at("install/bin/claudius");
    lab.program(&binary::bundled_under(&lab.root.join("install")), "install");
    let link = lab.world.project.join("claudius");
    symlink(&exe, &link).unwrap();
    let server = lab.start(&link, &[]);
    drop(prompt(&server, &server.create_session(&lab.world)));
    lab.ran_own("a session of a linked server");
}

/// The CLI starts in the session's folder, where the same relative path can
/// name another program.
#[test]
fn a_relative_claude_bin_is_taken_from_the_servers_cwd() {
    let lab = Lab::new();
    let exe = lab.server_at("install/bin/claudius");
    // From `repos/ws` this is `cli/claude`; from `repos/deep/two` it is
    // `repos/cli/claude`.
    lab.program(&lab.root.join("cli/claude"), "install");
    lab.program(&lab.root.join("repos/cli/claude"), "workspace");
    let two = lab.root.join("repos/deep/two");
    std::fs::create_dir_all(&two).unwrap();
    let server = lab.start(&exe, &["--claude-bin", "../../cli/claude"]);
    add_workspace(&server, &two);
    let (st, body) = post(&server, "/api/sessions", &json!({"cwd": two}));
    assert_eq!(st, 200, "{body}");
    drop(prompt(&server, body["id"].as_str().unwrap()));
    lab.ran_own("a relative --claude-bin");
    drop(server);

    // A bare name that only relative and empty `PATH` entries have.
    let out = Command::new(&exe)
        .args(["--no-next", "--claude-bin", "claude"])
        .current_dir(&lab.world.project)
        .env("PATH", "::.:node_modules/.bin")
        .env("HOME", &lab.world.home)
        .env("CLAUDIUS_STATE_HOME", &lab.world.home)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        err.contains("no claude in the absolute folders on PATH"),
        "{err}"
    );
    lab.ran_nothing("a bare name only relative entries have");
}
