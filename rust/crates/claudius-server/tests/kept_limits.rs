//! What limits a chat stays in force: the permission mode picked for it, the
//! caps of its workspace and the sandbox's stricter settings; and what a save
//! or an import of them refuses or leaves out.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{Server, World, http, wait_until};
use serde_json::{Value, json};

const STOP: Duration = Duration::from_secs(20);

fn ask(port: u16, method: &str, path: &str, body: &Value) -> (u16, Value) {
    let (status, text) = http(port, method, path, &body.to_string());
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn call(port: u16, method: &str, path: &str, body: &Value) -> Value {
    let (status, v) = ask(port, method, path, body);
    assert!(status < 300, "{method} {path}: {status} {v}");
    v
}

fn workspace(port: u16, root: &Path, defaults: &Value) -> String {
    let body = json!({"name": "w", "rootPath": root, "defaults": defaults});
    let made = call(port, "POST", "/api/workspaces", &body);
    made["id"].as_str().unwrap().to_owned()
}

/// A saved chat of the project with one prompt in `mode`, a minute ago.
fn transcript(world: &World, id: &str, mode: &str) {
    let cwd = world.project.display().to_string();
    let at = chrono::DateTime::from_timestamp_millis(claudius_core::now_ms() - 60_000)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let line = json!({"type": "user", "uuid": "22222222-2222-4222-8222-222222222222",
        "parentUuid": null, "sessionId": id, "permissionMode": mode, "timestamp": at,
        "cwd": cwd, "message": {"role": "user", "content": "hi"}});
    for base in [world.home.join(".claude"), world.config.clone()] {
        let dir = base
            .join("projects")
            .join(claudius_core::paths::encode_project_dir(&cwd));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    }
}

fn mode(port: u16, id: &str) -> Value {
    call(port, "GET", &format!("/api/sessions/{id}/mode"), &json!({}))["mode"].clone()
}

#[test]
fn a_narrower_mode_survives_a_tab_switch_and_a_restart() {
    let world = World::new();
    let env = [("FAKE_CLAUDE_SCRIPT", "{}")];
    let server = Server::spawn(&world, &env);
    let defaults = json!({"permissionMode": "bypassPermissions"});
    workspace(server.port, &world.project, &defaults);
    let id = server.create_session(&world);
    assert_eq!(mode(server.port, &id), "bypassPermissions");
    let picked = json!({"mode": "acceptEdits"});
    let path = format!("/api/sessions/{id}/mode");
    call(server.port, "POST", &path, &picked);
    let resume = json!({ "resume": id });
    call(server.port, "POST", "/api/sessions", &resume);
    assert_eq!(mode(server.port, &id), "acceptEdits", "tab switch");
    server.stop(STOP);

    transcript(&world, &id, "bypassPermissions");
    let server = Server::spawn(&world, &env);
    let asked = format!("/api/sessions/{id}/mode?resume=1");
    assert_eq!(
        call(server.port, "GET", &asked, &json!({}))["mode"],
        "acceptEdits"
    );
    call(server.port, "POST", "/api/sessions", &resume);
    assert_eq!(mode(server.port, &id), "acceptEdits", "restart");
    server.stop(STOP);
}

#[test]
fn a_wider_mode_goes_back_to_the_workspaces() {
    let world = World::new();
    let server = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", "{}")]);
    let defaults = json!({"permissionMode": "acceptEdits"});
    workspace(server.port, &world.project, &defaults);
    let id = server.create_session(&world);
    let path = format!("/api/sessions/{id}/mode");
    let picked = json!({"mode": "bypassPermissions"});
    call(server.port, "POST", &path, &picked);
    call(
        server.port,
        "POST",
        "/api/sessions",
        &json!({ "resume": id }),
    );
    assert_eq!(mode(server.port, &id), "acceptEdits");
    server.stop(STOP);
}

#[test]
fn limits_are_saved_as_numbers_or_not_at_all() {
    let world = World::new();
    let server = Server::spawn(&world, &[]);
    let path = format!("/api/limits?cwd={}", world.project.display());
    let caps = json!({"projectDailyUsd": 5, "sessionUsd": 0, "maxSubagents": 3});
    call(server.port, "PUT", &path, &caps);
    for (key, bad) in [
        ("sessionUsd", "\"5\""),
        ("projectDailyUsd", "-1"),
        ("maxSubagents", "null"),
        ("maxWebSearches", "1e400"),
    ] {
        let (status, text) = http(server.port, "PUT", &path, &format!("{{\"{key}\":{bad}}}"));
        assert_eq!(status, 400, "{key} {bad}: {text}");
        assert!(text.contains(key), "{text}");
        let now = call(server.port, "GET", &path, &json!({}));
        assert_eq!(now["limits"], caps, "{key} {bad}");
    }
    server.stop(STOP);
}

#[test]
fn a_workspaces_caps_are_saved_as_numbers_or_not_at_all() {
    let world = World::new();
    let server = Server::spawn(&world, &[]);
    let root = &world.project;
    let good = json!({"maxTurns": 7, "maxBudgetUsd": 2.5});
    let id = workspace(server.port, root, &good);
    let path = format!("/api/workspaces/{id}");
    for bad in [
        json!({"maxTurns": 0, "maxBudgetUsd": 2.5}),
        json!({"maxTurns": "7", "maxBudgetUsd": 2.5}),
        json!({"maxTurns": 7, "maxBudgetUsd": -1}),
        json!({"maxTurns": 7, "maxBudgetUsd": 2.5, "sandboxNetworkAllowedDomains": "a.b"}),
    ] {
        let (status, v) = ask(server.port, "PATCH", &path, &json!({ "defaults": bad }));
        assert_eq!(status, 400, "{bad}: {v}");
        let now = call(server.port, "GET", &path, &json!({}));
        assert_eq!(now["defaults"]["maxTurns"], 7);
        assert_eq!(now["defaults"]["maxBudgetUsd"], 2.5);
        let other = json!({"name": "x", "rootPath": root, "defaults": bad});
        assert_eq!(
            ask(server.port, "POST", "/api/workspaces", &other).0,
            400,
            "{bad}"
        );
    }
    // What is there already doesn't stop another change.
    let file = world.home.join(".claude/.claudius/workspaces.json");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replace("\"maxTurns\": 7", "\"maxTurns\": \"soon\""),
    )
    .unwrap();
    let change = json!({"defaults": {"maxTurns": "soon", "maxBudgetUsd": 3}});
    call(server.port, "PATCH", &path, &change);
    server.stop(STOP);
}

/// A server whose CLI writes its arguments and environment to files.
struct Seen {
    world: World,
    server: Server,
    argv: PathBuf,
    env: PathBuf,
}

impl Seen {
    fn new(env: &[(&str, &str)]) -> Seen {
        let world = World::new();
        let at = |name: &str| world.root.path().join(name);
        let (argv, seen) = (at("argv"), at("env"));
        let mut all = vec![
            ("FAKE_CLAUDE_ARGV", argv.to_str().unwrap()),
            ("FAKE_CLAUDE_ENV", seen.to_str().unwrap()),
        ];
        all.extend_from_slice(env);
        let server = Server::spawn(&world, &all);
        Seen {
            world,
            server,
            argv,
            env: seen,
        }
    }

    /// The arguments of the CLI that a new chat starts.
    fn args(&self, body: &Value) -> String {
        for file in [&self.argv, &self.env] {
            let _ = std::fs::remove_file(file);
        }
        let mut body = body.clone();
        body["cwd"] = json!(self.world.project);
        call(self.server.port, "POST", "/api/sessions", &body);
        let read = |file: &PathBuf| std::fs::read_to_string(file).unwrap_or_default();
        wait_until("the CLI", STOP, || {
            serde_json::from_str::<Value>(&read(&self.argv)).is_ok()
                && serde_json::from_str::<Value>(&read(&self.env)).is_ok()
        });
        let args: Vec<String> = serde_json::from_str(&read(&self.argv)).unwrap();
        args.join(" ")
    }
}

#[test]
fn a_chat_has_its_workspaces_caps_whatever_their_spelling() {
    let s = Seen::new(&[]);
    let defaults = json!({"maxTurns": 7, "maxBudgetUsd": 3});
    workspace(s.server.port, &s.world.project, &defaults);
    // One it can't read isn't a new cap.
    let args = s.args(&json!({"maxTurns": true, "maxBudgetUsd": "two"}));
    assert!(args.contains("--max-turns=7"), "{args}");
    assert!(args.contains("--max-budget-usd=3"), "{args}");
    let file = s.world.home.join(".claude/.claudius/workspaces.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let text = text.replace("\"maxTurns\": 7", "\"maxTurns\": \"8\"");
    std::fs::write(&file, text).unwrap();
    let args = s.args(&json!({}));
    assert!(args.contains("--max-turns=8"), "{args}");
    s.server.stop(STOP);
}

#[test]
fn stricter_sandbox_settings_win() {
    let s = Seen::new(&[]);
    let defaults = json!({"sandboxEnabled": true});
    let id = workspace(s.server.port, &s.world.project, &defaults);
    let args = s.args(&json!({}));
    assert!(
        args.contains(r#""autoAllowBashIfSandboxed":true"#),
        "{args}"
    );
    assert!(args.contains(r#""failIfUnavailable":false"#), "{args}");
    assert!(!args.contains("allowUnsandboxedCommands"), "{args}");

    let dir = s.world.project.join(".claude");
    std::fs::create_dir_all(&dir).unwrap();
    let own = json!({"sandbox": {"autoAllowBashIfSandboxed": false, "failIfUnavailable": true}});
    std::fs::write(dir.join("settings.local.json"), own.to_string()).unwrap();
    let inside = json!({"defaults": {"sandboxEnabled": true,
                                     "sandboxDisallowUnsandboxedCommands": true}});
    let path = format!("/api/workspaces/{id}");
    call(s.server.port, "PATCH", &path, &inside);
    let args = s.args(&json!({}));
    assert!(
        args.contains(r#""autoAllowBashIfSandboxed":false"#),
        "{args}"
    );
    assert!(args.contains(r#""failIfUnavailable":true"#), "{args}");
    assert!(
        args.contains(r#""allowUnsandboxedCommands":false"#),
        "{args}"
    );
    s.server.stop(STOP);
}

#[test]
fn the_servers_own_names_stay_with_the_server() {
    let s = Seen::new(&[("CLAUDIUS_CHAT_ADMIN_TOKEN", "a-stand-in")]);
    s.args(&json!({}));
    let env: serde_json::Map<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(&s.env).unwrap()).unwrap();
    assert!(env.contains_key("FAKE_CLAUDE_ENV"));
    let there = env.contains_key("CLAUDIUS_CHAT_ADMIN_TOKEN");
    assert!(!there, "CLAUDIUS_CHAT_ADMIN_TOKEN is there");
    s.server.stop(STOP);
}

#[test]
fn a_rule_on_an_mcp_parameter_names_it_and_its_value() {
    let world = World::new();
    let server = Server::spawn(&world, &[]);
    let add = |rule: &str| {
        let body = json!({"scope": "local", "cwd": world.project,
                          "ruleDelta": {"kind": "deny", "add": [rule], "remove": []}});
        ask(server.port, "POST", "/api/settings/permissions", &body)
    };
    for bad in ["mcp__x__y(foo)", "mcp__x__y(*)"] {
        let (status, v) = add(bad);
        assert_eq!(status, 400, "{bad}: {v}");
        assert!(v["error"].as_str().unwrap().contains("param:value"), "{v}");
    }
    assert_eq!(add("mcp__x__y(repo:acme*)").0, 200);
    server.stop(STOP);
}

#[test]
fn an_import_leaves_out_what_claude_code_doesnt_read() {
    let world = World::new();
    let server = Server::spawn(&world, &[]);
    let user = world.home.join(".claude/settings.json");
    std::fs::create_dir_all(user.parent().unwrap()).unwrap();
    std::fs::write(
        &user,
        r#"{"cleanupPeriodDays":30,"permissions":{"deny":["Read(./x)"]}}"#,
    )
    .unwrap();
    call(
        server.port,
        "PUT",
        "/api/updater/settings",
        &json!({"mode": "disabled"}),
    );
    let good = json!({"type": "command", "command": "true"});
    let bundle = json!({
        "version": 1,
        "system": {
            "userSettings": {"cleanupPeriodDays": 0, "language": "en"},
            "updaterSettings": {"mode": "cc-merge", "intervalHours": 12, "branch": "-x"},
        },
        "customizations": [],
        "workspaces": [{
            "meta": {"id": "wks_000000000001", "name": "w", "rootPath": world.project,
                     "icon": {"kind": "letter", "letter": "W", "color": "#fff"},
                     "defaults": {"maxTurns": "7", "maxBudgetUsd": "lots", "model": "m"}},
            "projectSettings": {
                "verbose": "yes",
                "language": "en",
                "statusLine": {"type": "command"},
                "hooks": {"PreToolUse": [{"hooks": [
                    {"type": "command", "command": "false", "timeout": 0}, good,
                    {"command": "false"}, {"type": "command"}, {"type": "no"},
                ]}]},
            },
        }],
    });
    let (status, done) = ask(server.port, "POST", "/api/settings/import", &bundle);
    assert_eq!((status, &done["state"]), (200, &json!("done")), "{done}");
    let read =
        |p: &Path| -> Value { serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap() };
    let now = read(&user);
    assert_eq!(now["cleanupPeriodDays"], 30);
    assert_eq!(now["language"], "en");
    let project = read(&world.project.join(".claude/settings.json"));
    assert_eq!(project.get("verbose"), None);
    assert_eq!(project.get("statusLine"), None);
    assert_eq!(project["language"], "en");
    assert_eq!(project["hooks"]["PreToolUse"][0]["hooks"], json!([good]));
    let log = done["log"].to_string();
    for name in [
        "cleanupPeriodDays",
        "verbose",
        "hooks.PreToolUse",
        "maxBudgetUsd",
        "branch",
    ] {
        assert!(log.contains(name), "{name}: {log}");
    }
    let all = call(server.port, "GET", "/api/workspaces", &json!({}));
    let defaults = &all["workspaces"][0]["defaults"];
    assert_eq!(defaults["maxTurns"], 7);
    assert_eq!(defaults.get("maxBudgetUsd"), None);
    // Without a mode, it asks.
    assert_eq!(defaults["permissionMode"], "default");
    for defaults in [json!(null), json!({}), json!({"permissionMode": null})] {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let bundle = json!({
            "version": 1, "system": {}, "customizations": [],
            "workspaces": [{"meta": {"id": "wks_000000000002", "name": "two", "rootPath": root,
                                     "defaults": defaults}}],
        });
        let (_, done) = ask(server.port, "POST", "/api/settings/import", &bundle);
        assert_eq!(done["state"], "done", "{done}");
        let all = call(server.port, "GET", "/api/workspaces", &json!({}));
        let all = all["workspaces"].as_array().unwrap();
        let new = all.iter().find(|w| w["rootPath"] == json!(root)).unwrap();
        assert_eq!(new["defaults"]["permissionMode"], "default", "{defaults}");
    }
    let updater = call(server.port, "GET", "/api/updater/settings", &json!({}));
    assert!(
        updater.to_string().contains(r#""mode":"disabled""#),
        "{updater}"
    );
    assert!(
        updater.to_string().contains(r#""intervalHours":12"#),
        "{updater}"
    );
    server.stop(STOP);
}

/// GF1114: the file of an import that waits for an answer is its owner's
/// only, and goes after a day.
#[test]
fn an_unfinished_import_is_private_and_kept_for_a_day() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    let dir = world.home.join(".claude/.claudius/imports");
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str, age: u64| {
        let path = dir.join(name);
        let f = std::fs::File::create(&path).unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(age * 3600))
            .unwrap();
        path
    };
    let (old, recent, other) = (
        file("imp_old.json", 25),
        file("imp_recent.json", 23),
        file("notes.txt", 99),
    );
    let server = Server::spawn(&world, &[]);
    wait_until("the old import to go", STOP, || !old.exists());
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    wait_until("the recent one to be private", STOP, || {
        mode(&recent) == 0o600
    });
    assert!(other.exists());
    let again = file("imp_old.json", 25);
    let bundle = json!({"version": 1, "system": {"userSettings": {"env": {"A": "b"}}},
        "customizations": [], "workspaces": [{"meta": {"id": "wks_000000000001", "name": "w",
            "rootPath": world.root.path().join("gone"),
            "icon": {"kind": "letter", "letter": "W", "color": "#fff"}, "defaults": {}}}]});
    let progress = call(server.port, "POST", "/api/settings/import", &bundle);
    let id = progress["importId"].as_str().unwrap_or_default();
    let waiting = dir.join(format!("{id}.json"));
    assert!(waiting.exists(), "{progress}");
    assert_eq!(mode(&waiting), 0o600);
    assert!(!again.exists());
    server.stop(STOP);
}

/// GF220: what a page didn't change keeps its newer value.
#[test]
fn a_save_changes_what_its_sender_changed() {
    let world = World::new();
    let server = Server::spawn(&world, &[]);
    let port = server.port;
    let path = format!("/api/limits?cwd={}", world.project.display());
    call(
        port,
        "PUT",
        &path,
        &json!({"projectDailyUsd": 2, "maxSubagents": 3}),
    );
    let form = json!({"projectDailyUsd": 5, "sessionUsd": 1, "maxWebSearches": 0, "maxSubagents": 0,
        "base": {"projectDailyUsd": 5, "sessionUsd": 0, "maxWebSearches": 0, "maxSubagents": 4}});
    let saved = call(port, "PUT", &path, &form);
    assert_eq!(
        saved["limits"],
        json!({"projectDailyUsd": 2, "sessionUsd": 1, "maxSubagents": 0})
    );

    let auto = "/api/settings/auto-mode";
    let list = |l: Value| json!({"patch": { "hard_deny": l }});
    call(port, "POST", auto, &list(json!(["$defaults", "a", "new"])));
    let mut edit = list(json!(["$defaults", "b"]));
    edit["base"] = json!({"hard_deny": ["$defaults", "a"]});
    let saved = call(port, "POST", auto, &edit);
    assert_eq!(
        saved["autoMode"]["hard_deny"],
        json!(["$defaults", "new", "b"])
    );
    // With nothing there any more, the list is the sender's.
    call(port, "DELETE", auto, &json!({}));
    let saved = call(port, "POST", auto, &edit);
    assert_eq!(saved["autoMode"]["hard_deny"], json!(["$defaults", "b"]));
    server.stop(STOP);
}

/// GF689.
#[test]
fn open_chats_follow_the_setting_for_messages_from_others() {
    let world = World::new();
    let log = world.root.path().join("control");
    let server = Server::spawn(
        &world,
        &[("FAKE_CLAUDE_CONTROL_LOG", log.to_str().unwrap())],
    );
    server.create_session(&world);
    let told = || {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        let lines = text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok());
        let settings = lines.filter_map(|l| {
            let of = |v: &Value| v["settings"].get("crossSessionInbound").cloned();
            of(&l).or_else(|| of(&l["request"]))
        });
        settings.collect::<Vec<_>>()
    };
    let save = |patch: Value| {
        let body = json!({"scope": "user", "patch": patch});
        call(server.port, "PUT", "/api/settings/full", &body);
    };
    save(json!({"set": {"crossSessionInbound": "refuse"}}));
    wait_until("the chat to be told", STOP, || told() == [json!("refuse")]);
    save(json!({"set": {"language": "en"}}));
    save(json!({"unset": ["crossSessionInbound"]}));
    wait_until("the chat to be told again", STOP, || {
        told() == [json!("refuse"), Value::Null]
    });
    // A folder's stricter one counts, as at a chat's start.
    let folder = world.project.join(".claude");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("settings.json"),
        r#"{"crossSessionInbound":"hold"}"#,
    )
    .unwrap();
    save(json!({"set": {"crossSessionInbound": "accept"}}));
    wait_until("the chat to be told the folder's", STOP, || {
        told().last() == Some(&json!("hold"))
    });
    server.stop(STOP);
}
