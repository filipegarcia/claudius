//! A request whose client goes away (GF76): the handler still runs to its
//! end, as a TS route handler does, and only streams and reads passed on to
//! Next end with the client.
//!
//! Each case sends a whole request on a real socket, waits for proof that
//! its handler is midway (a mark from the fake CLI, a started command, a hit
//! on a fake endpoint), closes the socket, gives hyper time to notice, and
//! only then lets the handler go on.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use claudius_core::paths::encode_project_dir;
use common::{Payload, Server, World, http, read_response, read_until, request_bytes, wait_until};
use serde_json::{Value, json};

const LONG: Duration = Duration::from_secs(20);
/// Long enough for hyper to see the socket close and drop the request.
const NOTICE: Duration = Duration::from_millis(400);

/// Send a request and don't read the answer.
fn begin(port: u16, method: &str, path: &str, body: &Value) -> TcpStream {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let text = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}",
        text.len()
    )
    .unwrap();
    s
}

/// The tab closes, and the server has noticed.
fn leave(s: TcpStream) {
    drop(s);
    std::thread::sleep(NOTICE);
}

fn call(port: u16, method: &str, path: &str, body: &Value) -> Value {
    let text = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let (status, answer) = http(port, method, path, &text);
    assert!(
        (200..300).contains(&status),
        "{method} {path}: {status} {answer}"
    );
    serde_json::from_str(&answer).unwrap()
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

fn wait_for(p: &Path, needle: &str) {
    wait_until(&format!("{needle} in {}", p.display()), LONG, || {
        read(p).contains(needle)
    });
}

/// A world, its server on a scripted CLI, and the files the CLI reports in.
struct Rig {
    world: World,
    server: Server,
    port: u16,
}

impl Rig {
    fn new(script: &Value) -> Rig {
        Rig::with(script, &[], &[])
    }

    fn with(script: &Value, args: &[&str], env: &[(&str, &str)]) -> Rig {
        let mut world = World::new();
        // Where a workspace move looks for transcripts, on both sides.
        world.config = world.home.join(".claude");
        std::fs::create_dir_all(&world.config).unwrap();
        let at = |name: &str| world.root.path().join(name).display().to_string();
        // Each CLI adds its pid to `pids`.
        let cli = world.root.path().join("claude.sh");
        std::fs::write(
            &cli,
            format!(
                "#!/bin/sh\necho $$ >> '{}'\nexec '{}' \"$@\"\n",
                at("pids"),
                common::fake_bin().display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = script.to_string();
        let files = [
            ("FAKE_CLAUDE_EVENTS", at("events")),
            ("FAKE_CLAUDE_CONTROL_LOG", at("control")),
            ("FAKE_CLAUDE_STDIN_TAP", at("stdin")),
            ("FAKE_CLAUDE_ENV", at("cli-env")),
        ];
        let mut all: Vec<(&str, &str)> = vec![("FAKE_CLAUDE_SCRIPT", &script)];
        all.extend(files.iter().map(|(k, v)| (*k, v.as_str())));
        all.extend_from_slice(env);
        let server = Server::spawn_args(&world, &cli, args, &all);
        let port = server.port;
        Rig {
            world,
            server,
            port,
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.world.root.path().join(name)
    }

    /// The gate a script's `$wait_file` and the shell commands wait for.
    fn gate(&self) -> PathBuf {
        self.world.project.join("gate")
    }

    fn open_gate(&self) {
        std::fs::write(self.gate(), "").unwrap();
    }

    fn cwd(&self) -> String {
        self.world.project.display().to_string()
    }

    /// A chat with a transcript on disk, live.
    fn chat(&self, id: &str) -> PathBuf {
        let dir = self
            .world
            .config
            .join("projects")
            .join(encode_project_dir(&self.cwd()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{id}.jsonl"));
        let line = json!({"type": "user", "uuid": "u0", "parentUuid": null, "sessionId": id,
            "cwd": self.cwd(), "timestamp": "2026-12-30T10:00:00.000Z",
            "message": {"role": "user", "content": "before"}});
        std::fs::write(&file, format!("{line}\n")).unwrap();
        self.start(id);
        file
    }

    fn start(&self, id: &str) {
        call(
            self.port,
            "POST",
            "/api/sessions",
            &json!({"cwd": self.cwd(), "resume": id}),
        );
    }

    fn stream(&self, id: &str, query: &str) -> TcpStream {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(
            s,
            "GET /api/sessions/{id}/stream{query} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
        )
        .unwrap();
        s
    }

    /// The session answers a prompt, and nothing started a second CLI on it
    /// beyond `clis`.
    fn works(&self, id: &str, clis: usize) {
        let mut s = self.stream(id, "");
        call(
            self.port,
            "POST",
            &format!("/api/sessions/{id}/input"),
            &json!({"text": "still there"}),
        );
        read_until(&mut s, "echo:still there", LONG);
        assert_eq!(read(&self.file("pids")).lines().count(), clis);
    }

    fn git(&self, args: &[&str]) -> String {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        let out = cmd
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&self.world.project)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn workspace(&self) -> String {
        let ws = call(
            self.port,
            "POST",
            "/api/workspaces",
            &json!({"name": "w", "rootPath": self.cwd()}),
        );
        let ws = ws.get("workspace").unwrap_or(&ws);
        ws["id"].as_str().unwrap().to_owned()
    }

    /// The workspace as a repository with one staged file and a
    /// `pre-commit` hook running `hook`.
    fn repo(&self, hook: &str) -> String {
        self.git(&["init", "-q"]);
        self.git(&["config", "user.name", "t"]);
        self.git(&["config", "user.email", "t@example.com"]);
        std::fs::write(self.world.project.join("f.txt"), "one\n").unwrap();
        self.git(&["add", "f.txt"]);
        let path = self.world.project.join(".git/hooks/pre-commit");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("#!/bin/sh\n{hook}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        self.workspace()
    }

    fn commits(&self) -> usize {
        self.git(&["rev-list", "--all"]).lines().count()
    }
}

/// Steps that report `mark`, then wait for the gate.
fn held(mark: &str) -> Value {
    json!([{"$mark": mark}, {"$wait_file": "gate"}])
}

/// A control request answered `{}` only once the gate opens.
fn held_control(mark: &str) -> Value {
    json!({"$before": held(mark), "$response": {}})
}

const ID: &str = "5e760000-0000-4000-8000-000000000001";
/// A CLI slow to exit once its stdin closes (within the 2 s close grace).
fn slow_exit() -> Value {
    json!({"on_eof": [{"$delay_ms": 1500}]})
}

// ------------------------------------------------ sessions: start and end

/// Regression guard: the start itself runs apart since GF77.
#[test]
fn a_start_leaves_one_working_session() {
    let rig = Rig::new(&json!({}));
    drop(begin(
        rig.port,
        "POST",
        "/api/sessions",
        &json!({"cwd": rig.cwd(), "resume": ID}),
    ));
    wait_until("a CLI", LONG, || !read(&rig.file("pids")).is_empty());
    rig.start(ID);
    rig.works(ID, 1);
}

#[test]
fn a_delete_finishes() {
    let rig = Rig::new(&slow_exit());
    let file = rig.chat(ID);
    let s = begin(
        rig.port,
        "DELETE",
        &format!("/api/sessions/file/{ID}"),
        &Value::Null,
    );
    wait_for(&rig.file("events"), "eof");
    assert!(file.exists(), "the delete waits for the CLI");
    leave(s);
    wait_until("the transcript to go", LONG, || !file.exists());
}

#[test]
fn a_workspace_move_finishes() {
    let rig = Rig::new(&slow_exit());
    let file = rig.chat(ID);
    let ws = rig.workspace();
    let to = rig.world.project.parent().unwrap().join("moved");
    std::fs::create_dir(&to).unwrap();
    let to = to.display().to_string();
    let s = begin(
        rig.port,
        "POST",
        &format!("/api/workspaces/{ws}/move-sessions"),
        &json!({"to": to}),
    );
    wait_for(&rig.file("events"), "eof");
    assert!(file.exists(), "the move waits for the CLI");
    leave(s);
    wait_until("the workspace to move", LONG, || {
        call(rig.port, "GET", "/api/workspaces", &Value::Null)
            .to_string()
            .contains(&format!("\"rootPath\":{}", json!(to)))
    });
    assert!(!file.exists());
    let moved = rig
        .world
        .config
        .join("projects")
        .join(encode_project_dir(&to))
        .join(format!("{ID}.jsonl"));
    assert!(moved.exists(), "the transcript is with the workspace");
}

fn store(active: &str) -> String {
    let profile = |id: &str| {
        json!({"id": id, "label": id, "kind": "api-key",
            "secret": format!("not-a-key-{id}"), "createdAt": "2026-01-01T00:00:00.000Z"})
    };
    json!({"profiles": [profile("acc_a"), profile("acc_b")], "activeProfileId": active,
        "autoRotateOnRateLimit": false})
    .to_string()
}

/// Regression guard: the rebuild itself runs apart since GF77.
#[test]
fn an_account_switch_finishes() {
    let rig = Rig::new(&slow_exit());
    let accounts = rig.world.home.join(".claude/.claudius/accounts.json");
    std::fs::create_dir_all(accounts.parent().unwrap()).unwrap();
    std::fs::write(&accounts, store("acc_a")).unwrap();
    rig.chat(ID);
    wait_for(&rig.file("cli-env"), "not-a-key-acc_a");
    std::fs::write(&accounts, store("acc_b")).unwrap();
    let s = begin(
        rig.port,
        "POST",
        &format!("/api/sessions/{ID}/account"),
        &Value::Null,
    );
    wait_for(&rig.file("events"), "eof");
    leave(s);
    wait_for(&rig.file("cli-env"), "not-a-key-acc_b");
    rig.works(ID, 2);
}

// ------------------------------------------------ sessions: a turn

#[test]
fn a_bash_command_reaches_the_chat_and_the_model() {
    let rig = Rig::new(&json!({}));
    rig.chat(ID);
    let s = begin(
        rig.port,
        "POST",
        &format!("/api/sessions/{ID}/bash"),
        &json!({"command": "touch started; while [ ! -e gate ]; do sleep 0.05; done; echo out-$((40+2))"}),
    );
    wait_until("the command", LONG, || {
        rig.world.project.join("started").exists()
    });
    leave(s);
    rig.open_gate();
    let mut stream = rig.stream(ID, "");
    read_until(&mut stream, "out-42", LONG);
    call(
        rig.port,
        "POST",
        &format!("/api/sessions/{ID}/input"),
        &json!({"text": "what did it print"}),
    );
    wait_for(&rig.file("stdin"), "what did it print");
    assert!(read(&rig.file("stdin")).contains("out-42"));
}

#[test]
fn a_model_switch_finishes() {
    let rig = Rig::new(&json!({"control": {"set_model": held_control("model")}}));
    rig.chat(ID);
    let s = begin(
        rig.port,
        "POST",
        &format!("/api/sessions/{ID}/model"),
        &json!({"model": "claude-test-9"}),
    );
    wait_for(&rig.file("events"), "model");
    leave(s);
    rig.open_gate();
    // Saved for the next session, and this one's.
    wait_for(
        &rig.world.home.join(".claude/settings.json"),
        "claude-test-9",
    );
    read_until(&mut rig.stream(ID, ""), "claude-test-9", LONG);
}

#[test]
fn an_effort_switch_finishes() {
    let rig = Rig::new(&json!({"control": {"apply_flag_settings": held_control("effort")}}));
    rig.chat(ID);
    let s = begin(
        rig.port,
        "POST",
        &format!("/api/sessions/{ID}/effort"),
        &json!({"level": "high"}),
    );
    wait_for(&rig.file("events"), "effort");
    assert!(!read(&rig.file("control")).contains("update_settings"));
    leave(s);
    rig.open_gate();
    // The second half: the level is saved.
    wait_for(&rig.file("control"), "update_settings");
}

#[test]
fn an_advisor_switch_finishes() {
    let rig = Rig::new(&json!({"control": {"apply_flag_settings": held_control("advisor")}}));
    rig.chat(ID);
    let path = format!("/api/sessions/{ID}/advisor");
    let s = begin(
        rig.port,
        "POST",
        &path,
        &json!({"model": "claude-opus-5-5"}),
    );
    wait_for(&rig.file("events"), "advisor");
    // The GET answers from the settings until the session has its own.
    let settings = rig.world.home.join(".claude/settings.json");
    wait_for(&settings, "advisorModel");
    std::fs::write(&settings, "{}").unwrap();
    leave(s);
    rig.open_gate();
    wait_until("the advisor", LONG, || {
        call(rig.port, "GET", &path, &Value::Null)["model"] == "claude-opus-5-5"
    });
}

#[test]
fn an_interrupt_finishes() {
    let mut reply = held_control("interrupt");
    reply["$response"] = json!({"still_queued": [], "cancelled_loop_wakeups": 1});
    let rig = Rig::new(&json!({"control": {"interrupt": reply}}));
    rig.chat(ID);
    let mut stream = rig.stream(ID, "");
    read_until(&mut stream, "replay_done", LONG);
    let s = begin(
        rig.port,
        "POST",
        &format!("/api/sessions/{ID}/interrupt"),
        &Value::Null,
    );
    wait_for(&rig.file("events"), "interrupt");
    leave(s);
    rig.open_gate();
    read_until(&mut stream, "loop_wakeups_cancelled", LONG);
}

/// The plan is taken off the pending list before the wait for the model
/// catalog, which comes with the CLI's `initialize` reply.
#[test]
fn a_plan_acceptance_reaches_the_cli() {
    let rig = Rig::new(&json!({"control": {"initialize": {"$before": [
        {"$send": {"subtype": "can_use_tool", "tool_name": "ExitPlanMode",
            "tool_use_id": "t1", "input": {"plan": "do it"}}, "$id": "plan-1"},
        {"$mark": "asked"},
        {"$wait_file": "gate"},
    ]}}}));
    call(
        rig.port,
        "POST",
        "/api/sessions",
        &json!({"cwd": rig.cwd(), "resume": ID, "model": "fake-model"}),
    );
    let mut stream = rig.stream(ID, "");
    let seen = read_until(&mut stream, "\"requestId\"", LONG);
    let at = seen.rfind("\"requestId\":\"").unwrap() + 13;
    let mut rest = seen[at..].to_owned();
    if !rest.contains('"') {
        rest.push_str(&read_until(&mut stream, "\"", LONG));
    }
    let request = rest.split('"').next().unwrap();
    let s = begin(
        rig.port,
        "POST",
        &format!("/api/sessions/{ID}/plan"),
        &json!({"requestId": request, "decision": {"kind": "accept", "mode": "auto"}}),
    );
    // It says nothing before the wait: give it time to get there.
    std::thread::sleep(NOTICE);
    leave(s);
    rig.open_gate();
    read_until(&mut stream, "\"mode\":\"auto\"", LONG);
    wait_for(&rig.file("stdin"), "\"allow\"");
}

// ------------------------------------------------ git, customizations

/// Two steps, `git add` then `git commit`, and the client leaves during the
/// first (held in a clean filter).
#[test]
fn a_commit_finishes() {
    let rig = Rig::new(&json!({}));
    let ws = rig.repo("true");
    let filter = "touch started; while [ ! -e gate ]; do sleep 0.05; done; cat";
    rig.git(&["config", "filter.slow.clean", filter]);
    let project = &rig.world.project;
    std::fs::write(project.join(".gitattributes"), "slow.txt filter=slow\n").unwrap();
    std::fs::write(project.join("slow.txt"), "two\n").unwrap();
    let s = begin(
        rig.port,
        "POST",
        &format!("/api/workspaces/{ws}/git/commit"),
        &json!({"message": "m", "stagePaths": ["slow.txt", "f.txt"]}),
    );
    wait_until("the filter", LONG, || project.join("started").exists());
    leave(s);
    rig.open_gate();
    wait_until("the commit", LONG, || rig.commits() == 1);
}

/// A CLI that holds its one answer back, and marks that it got to it.
fn slow_answer() -> Value {
    json!({"turns": [{"steps": [{"$mark": "asked"}, {"$wait_file": "gate"},
        {"$text": "A tidy change."}, {"$mark": "answered"}]}]})
}

/// Regression guard: the answer is only returned, never stored, and a dropped
/// query let its CLI finish and exit before the layer too.
#[test]
fn a_commit_message_finishes() {
    let rig = Rig::new(&slow_answer());
    let ws = rig.repo("true");
    std::fs::write(rig.world.project.join("new.txt"), "new\n").unwrap();
    let s = begin(
        rig.port,
        "POST",
        &format!("/api/workspaces/{ws}/git/commit-message"),
        &json!({"paths": ["new.txt"]}),
    );
    wait_for(&rig.file("events"), "asked");
    leave(s);
    rig.open_gate();
    wait_for(&rig.file("events"), "answered");
    wait_for(&rig.file("events"), "eof");
}

#[test]
fn a_customization_description_is_saved() {
    let live = tempfile::tempdir().unwrap();
    std::fs::write(live.path().join("a.txt"), "a\n").unwrap();
    let live_dir = live.path().canonicalize().unwrap().display().to_string();
    let rig = Rig::with(&slow_answer(), &[], &[("CLAUDIUS_LIVE_SOURCE", &live_dir)]);
    let (status, made) = http(
        rig.port,
        "POST",
        "/api/customizations",
        r#"{"name":"mine"}"#,
    );
    assert!((200..300).contains(&status), "{made}");
    let root = rig.world.home.join(".claude/.claudius/customizations");
    let id = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with("cust_"))
        .unwrap();
    let store = claudius_core::customizations::Store::new(root.display().to_string());
    std::fs::write(
        Path::new(&store.customization_src_dir(&id)).join("a.txt"),
        "changed\n",
    )
    .unwrap();
    // The mirror's gate: the CLI runs in it.
    let gate = Path::new(&store.customization_src_dir(&id)).join("gate");
    let s = begin(
        rig.port,
        "POST",
        &format!("/api/customizations/{id}/description"),
        &Value::Null,
    );
    wait_for(&rig.file("events"), "asked");
    leave(s);
    std::fs::write(gate, "").unwrap();
    wait_for(&root.join("index.json"), "A tidy change.");
}

// ------------------------------------------------ outbound requests

/// A one-route endpoint that tells when it was asked and answers `body` once
/// told to.
fn slow_endpoint(body: String) -> (String, mpsc::Receiver<String>, mpsc::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (hit, hits) = mpsc::channel();
    let (go, told) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut conn = conn.unwrap();
            let head = read_request(&mut conn);
            if hit.send(head).is_err() || told.recv().is_err() {
                return;
            }
            let _ = write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = conn.shutdown(Shutdown::Write);
        }
    });
    (base, hits, go)
}

/// One request, its body included.
fn read_request(conn: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let text = String::from_utf8_lossy(&buf).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let len = head
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .map_or(0, |(_, v)| v.trim().parse().unwrap());
            if body.len() >= len {
                return text;
            }
        }
        match conn.read(&mut chunk) {
            Ok(0) | Err(_) => return text,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

#[test]
fn a_browser_sign_in_is_saved() {
    let (base, hits, go) = slow_endpoint(
        json!({"token_type": "Bearer", "access_token": "not-a-token-1",
            "refresh_token": "not-a-token-2", "expires_in": 31536000, "scope": "user:inference",
            "account": {"uuid": "11111111-2222-4333-8444-555555555555",
                "email_address": "fake.user@example.com"}})
        .to_string(),
    );
    let rig = Rig::with(
        &json!({}),
        &[],
        &[("CLAUDIUS_DEV", "1"), ("CLAUDIUS_DEV_FETCH_BASE", &base)],
    );
    let path = "/api/accounts/oauth";
    let flow = call(rig.port, "POST", path, &json!({"action": "start"}));
    let code = format!("c#{}", flow["state"].as_str().unwrap());
    let s = begin(
        rig.port,
        "POST",
        path,
        &json!({"action": "complete", "flowId": flow["flowId"], "code": code, "label": "mine"}),
    );
    let asked = hits.recv_timeout(LONG).unwrap();
    assert!(asked.contains("/v1/oauth/token"), "{asked}");
    leave(s);
    go.send(()).unwrap();
    wait_for(
        &rig.world.home.join(".claude/.claudius/accounts.json"),
        "not-a-token-1",
    );
}

#[test]
fn a_price_refresh_finishes_and_later_ones_still_run() {
    let (base, hits, go) = slow_endpoint(
        json!({"claude-test-9": {"input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6}})
            .to_string(),
    );
    let rig = Rig::with(
        &json!({}),
        &[],
        &[
            ("CLAUDIUS_DEV", "1"),
            ("CLAUDIUS_DEV_FETCH_BASE", &base),
            ("CLAUDIUS_DISABLE_PRICE_REFRESH", ""),
        ],
    );
    let s = begin(rig.port, "POST", "/api/cost/refresh-prices", &Value::Null);
    hits.recv_timeout(LONG).unwrap();
    leave(s);
    go.send(()).unwrap();
    let cache = rig.world.home.join(".claude/.claudius-litellm-prices.json");
    wait_for(&cache, "claude-test-9");
    // Stale: the next read refreshes in the background.
    let old = std::time::SystemTime::now() - Duration::from_secs(48 * 3600);
    std::fs::File::options()
        .write(true)
        .open(&cache)
        .unwrap()
        .set_modified(old)
        .unwrap();
    call(rig.port, "GET", "/api/cost/overview", &Value::Null);
    hits.recv_timeout(LONG)
        .expect("a stale price read refreshes");
    go.send(()).unwrap();
}

// ------------------------------------------------ what ends with the client

/// `tab` gets the holder slot, which a stream that is still subscribed keeps.
fn holds(rig: &Rig, tab: &str) {
    let mut s = rig.stream(ID, &format!("?tabId={tab}"));
    let seen = read_until(&mut s, "holder_changed", LONG);
    let seen = seen + &read_until(&mut s, "\n\n", LONG);
    assert!(seen.contains(&format!("\"holderId\":\"{tab}\"")), "{seen}");
}

#[test]
fn a_dropped_stream_frees_its_subscriber() {
    let rig = Rig::new(&json!({}));
    rig.chat(ID);
    let mut a = rig.stream(ID, "?tabId=tab-a");
    read_until(&mut a, "\"holderId\":\"tab-a\"", LONG);
    leave(a);
    holds(&rig, "tab-b");
}

/// Still waiting for its session when the client left: it subscribes once
/// the session is there, and is gone again at once.
#[test]
fn a_stream_dropped_before_its_head_frees_its_subscriber() {
    let rig = Rig::new(&slow_exit());
    let accounts = rig.world.home.join(".claude/.claudius/accounts.json");
    std::fs::create_dir_all(accounts.parent().unwrap()).unwrap();
    std::fs::write(&accounts, store("acc_a")).unwrap();
    rig.chat(ID);
    let switch = begin(
        rig.port,
        "POST",
        &format!("/api/sessions/{ID}/account"),
        &Value::Null,
    );
    wait_for(&rig.file("events"), "eof");
    let a = rig.stream(ID, "?tabId=tab-a");
    a.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    assert!((&a).read(&mut [0]).is_err(), "no head yet");
    leave(a);
    wait_until("the second CLI", LONG, || {
        read(&rig.file("pids")).lines().count() == 2
    });
    std::thread::sleep(NOTICE);
    holds(&rig, "tab-b");
    drop(switch);
}

/// A `next` that takes connections one at a time.
fn next_server() -> (String, TcpListener) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    (format!("http://{}", l.local_addr().unwrap()), l)
}

/// Whether the peer closed `conn` within `t`.
fn closed_within(conn: &mut TcpStream, t: Duration) -> bool {
    conn.set_read_timeout(Some(t)).unwrap();
    matches!(conn.read(&mut [0u8; 64]), Ok(0))
}

#[test]
fn a_read_passed_to_next_ends_with_the_client_and_a_write_does_not() {
    let (base, next) = next_server();
    let rig = Rig::with(&json!({}), &["--next", &base], &[]);
    let s = begin(rig.port, "GET", "/api/not-ported/stream", &Value::Null);
    let (mut up, _) = next.accept().unwrap();
    assert!(read_request(&mut up).starts_with("GET /api/not-ported/stream"));
    drop(s);
    assert!(
        closed_within(&mut up, Duration::from_secs(5)),
        "Next has to see the client leave"
    );

    let s = begin(rig.port, "POST", "/api/not-ported", &json!({"a": 1}));
    let (mut up, _) = next.accept().unwrap();
    assert!(read_request(&mut up).ends_with(r#"{"a":1}"#));
    drop(s);
    assert!(!closed_within(&mut up, Duration::from_secs(1)));
}

/// The bytes that did arrive are a valid body: running it would act on half
/// a request, which Next never does (its `finalize()` throws first).
#[test]
fn an_upload_cut_off_by_the_client_is_not_acted_on() {
    let rig = Rig::new(&json!({}));
    rig.chat(ID);
    let path = format!("/api/sessions/{ID}/bash");
    for (framing, file) in [
        ("Content-Length: 500", "sized"),
        ("Transfer-Encoding: chunked", "chunked"),
    ] {
        let body = json!({"command": format!("touch {file}")}).to_string();
        let body = if file == "chunked" {
            format!("{:x}\r\n{body}\r\n", body.len())
        } else {
            body
        };
        let mut s = TcpStream::connect(("127.0.0.1", rig.port)).unwrap();
        write!(
            s,
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n{framing}\r\n\r\n{body}"
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        leave(s);
    }
    // The shell runs commands in order: these two would come first.
    call(rig.port, "POST", &path, &json!({"command": "touch last"}));
    for file in ["sized", "chunked"] {
        assert!(!rig.world.project.join(file).exists(), "{file}");
    }
}

// ------------------------------------------------ the layer itself

/// Request and hang-up are both there when the server first looks.
#[test]
fn a_client_that_hangs_up_at_once_is_still_served() {
    let (base, next) = next_server();
    let rig = Rig::with(&json!({}), &["--next", &base], &[]);
    let ws = rig.workspace();
    let path = format!("/api/workspaces/{ws}/git/commit-draft");
    for i in 0..20 {
        let text = format!("draft {i}");
        drop(begin(rig.port, "POST", &path, &json!({ "message": text })));
        wait_until(&text, Duration::from_secs(5), || {
            call(rig.port, "GET", &path, &Value::Null)["message"] == *text
        });
    }
    // A bare request, whose end hyper reads right after its head.
    for i in 0..20 {
        let text = format!("doomed {i}");
        call(rig.port, "POST", &path, &json!({ "message": text }));
        drop(begin(rig.port, "DELETE", &path, &Value::Null));
        wait_until("the draft to go", Duration::from_secs(5), || {
            call(rig.port, "GET", &path, &Value::Null)["message"] != *text
        });
    }
    // And a write for Next.
    for _ in 0..5 {
        drop(begin(rig.port, "POST", "/api/not-ported", &json!({"a": 1})));
        let (mut up, _) = next.accept().unwrap();
        assert!(read_request(&mut up).ends_with(r#"{"a":1}"#));
    }
}

/// A panic is Next's empty 500, and the connection stays: closed without an
/// answer, a browser would send the request again by itself (GF977).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panic_answers_500_and_keeps_the_connection() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static RUNS: AtomicU32 = AtomicU32::new(0);
    let app = axum::Router::new()
        .route("/", axum::routing::get(|| async { "fine" }))
        .fallback(|| async {
            RUNS.fetch_add(1, Ordering::SeqCst);
            // After an `.await`, so not in the first poll.
            tokio::task::yield_now().await;
            if true {
                panic!("the handler failed");
            }
        })
        .layer(axum::middleware::from_fn(claudius_server::finish::layer));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await });
    let got = tokio::task::spawn_blocking(move || {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(LONG)).unwrap();
        s.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .unwrap();
        let mut first = Vec::new();
        while !first.ends_with(b"fine") {
            let mut byte = [0];
            s.read_exact(&mut byte).unwrap();
            first.push(byte[0]);
        }
        s.write_all(&request_bytes("POST", "/boom", Payload::None))
            .unwrap();
        read_response(&mut s)
    })
    .await
    .unwrap();
    assert_eq!((got.status, got.body.as_slice()), (500, &b""[..]));
    assert_eq!(RUNS.load(Ordering::SeqCst), 1);
}

/// A commit still running when the server is told to stop gets the exit's
/// 6.5 s for file jobs, and no more.
#[test]
fn a_shutdown_waits_a_little_for_what_runs_on() {
    for (secs, committed) in [("1", true), ("14", false)] {
        let rig = Rig::new(&json!({}));
        let ws = rig.repo(&format!("touch started; sleep {secs}"));
        let s = begin(
            rig.port,
            "POST",
            &format!("/api/workspaces/{ws}/git/commit"),
            &json!({"message": "m"}),
        );
        wait_until("the hook", LONG, || {
            rig.world.project.join("started").exists()
        });
        leave(s);
        let Rig { world, server, .. } = rig;
        // The Electron shell kills the server after 8 s.
        let (status, log, _) = server.stop(Duration::from_secs(8));
        assert!(status.success(), "{status}: {log}");
        let head = world.project.join(".git/refs/heads");
        let made = || std::fs::read_dir(&head).unwrap().flatten().count() == 1;
        assert_eq!(made(), committed, "a hook of {secs} s");
        // Git outlives the server, so the slow one is made too (GF1109).
        wait_until("the commit", LONG, made);
    }
}
