//! What the settings and hooks routes check before they write: a value that
//! Claude Code's reader doesn't take isn't saved, one the file already has
//! doesn't stop another save, and a chat says when a file isn't used. Also
//! which hook a removal is for.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{Server, World, http, read_until};
use serde_json::{Value, json};

struct Fixture {
    world: World,
    server: Server,
    local: PathBuf,
}

impl Fixture {
    fn new(env: &[(&str, &str)]) -> Fixture {
        let world = World::new();
        let server = Server::spawn(&world, env);
        let body = json!({"name": "w", "rootPath": world.project}).to_string();
        let (status, text) = http(server.port, "POST", "/api/workspaces", &body);
        assert!(status < 300, "{text}");
        let local = world.project.join(".claude/settings.local.json");
        std::fs::create_dir_all(local.parent().unwrap()).unwrap();
        Fixture {
            world,
            server,
            local,
        }
    }

    /// Sends `body` for the project's `settings.local.json`.
    fn send(&self, method: &str, path: &str, mut body: Value) -> (u16, String) {
        body["scope"] = json!("local");
        body["cwd"] = json!(self.world.project);
        http(self.server.port, method, path, &body.to_string())
    }

    fn file(&self) -> Value {
        read(&self.local)
    }

    fn stop(self) {
        self.server.stop(Duration::from_secs(20));
    }
}

fn read(file: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

#[test]
fn a_save_that_brings_in_an_unread_value_is_refused() {
    let f = Fixture::new(&[]);
    let before = json!({"env": {"A": "1"}, "permissions": {"deny": ["Bash(rm:*)"]}});
    std::fs::write(&f.local, before.to_string()).unwrap();
    let full = "/api/settings/full";
    for body in [
        json!({"patch": {"set": {"cleanupPeriodDays": -1}, "unset": []}}),
        json!({"patch": {"set": {"cleanupPeriodDays": 1.5}, "unset": []}}),
        json!({"settings": {"cleanupPeriodDays": "30"}}),
        json!({"settings": {"env": "A=1"}}),
    ] {
        let (status, text) = f.send("PUT", full, body.clone());
        assert_eq!(status, 400, "{body}: {text}");
        assert!(text.contains("Not saved: "), "{text}");
        assert_eq!(f.file(), before, "{body}");
    }
    let good = json!({"patch": {"set": {"cleanupPeriodDays": 30}, "unset": []}});
    assert_eq!(f.send("PUT", full, good).0, 200);
    assert_eq!(f.file()["cleanupPeriodDays"], 30);
    f.stop();
}

#[test]
fn a_value_that_is_there_already_stops_no_other_save() {
    let f = Fixture::new(&[]);
    std::fs::write(&f.local, r#"{"cleanupPeriodDays":-1}"#).unwrap();
    let full = "/api/settings/full";
    let other = json!({"patch": {"set": {"language": "pt"}, "unset": []}});
    assert_eq!(f.send("PUT", full, other).0, 200);
    assert_eq!(f.file(), json!({"cleanupPeriodDays": -1, "language": "pt"}));
    let whole = json!({"settings": {"cleanupPeriodDays": -1}});
    assert_eq!(f.send("PUT", full, whole).0, 200);
    let fixed = json!({"settings": {"cleanupPeriodDays": 1}});
    assert_eq!(f.send("PUT", full, fixed).0, 200);
    f.stop();
}

fn hook(extra: Value) -> Value {
    let mut h = json!({"type": "command", "command": "true"});
    for (k, v) in extra.as_object().unwrap() {
        h[k] = v.clone();
    }
    json!({"matcher": "Bash", "hooks": [h]})
}

#[test]
fn a_hook_claude_code_would_not_read_is_refused() {
    let f = Fixture::new(&[]);
    for group in [
        hook(json!({"timeout": 0})),
        hook(json!({"type": "http", "url": "example.com/x"})),
        json!({"hooks": [{"type": "agent", "agent": "x"}]}),
        json!({"hooks": [{"type": "mcp_tool", "tool": "x"}]}),
    ] {
        for event in ["PreToolUse", "Stop"] {
            let body = json!({"event": event, "group": group});
            let (status, text) = f.send("POST", "/api/hooks", body);
            assert_eq!(status, 400, "{group}: {text}");
            assert!(!f.local.exists());
        }
    }
    let good = hook(json!({"timeout": 5}));
    let body = json!({"event": "PreToolUse", "group": good});
    assert_eq!(f.send("POST", "/api/hooks", body).0, 200);
    assert_eq!(f.file(), json!({"hooks": {"PreToolUse": [good]}}));
    f.stop();
}

#[test]
fn an_if_is_for_the_events_that_read_it() {
    let f = Fixture::new(&[]);
    let group = hook(json!({"if": "Bash(git *)"}));
    for event in ["Stop", "UserPromptSubmit", "ConfigChange"] {
        let (status, text) = f.send(
            "POST",
            "/api/hooks",
            json!({"event": event, "group": group}),
        );
        assert_eq!(status, 400, "{event}: {text}");
        assert!(text.contains("never runs on"), "{text}");
        assert!(!f.local.exists());
    }
    for event in ["PreToolUse", "PreSkillShellCommand"] {
        let (status, text) = f.send(
            "POST",
            "/api/hooks",
            json!({"event": event, "group": group}),
        );
        assert_eq!(status, 200, "{event}: {text}");
    }
    f.stop();
}

#[test]
fn an_agents_limits_are_kept_or_refused() {
    let f = Fixture::new(&[]);
    let put = |extra: Value| {
        let mut def = json!({"description": "d", "prompt": "p"});
        for (k, v) in extra.as_object().unwrap() {
            def[k] = v.clone();
        }
        f.send(
            "PUT",
            "/api/agents/db",
            json!({"name": "a", "definition": def}),
        )
    };
    for (field, value) in [
        ("tools", json!("Read")),
        ("tools", json!([1])),
        ("disallowedTools", json!("Bash")),
        ("permissionMode", json!("careful")),
        ("mcpServers", json!(["x"])),
    ] {
        let (status, text) = put(json!({field: value}));
        assert_eq!(status, 400, "{field}: {text}");
        assert!(text.contains(field), "{text}");
    }
    let good = json!({"tools": ["Read"], "disallowedTools": [], "permissionMode": "plan"});
    let (status, text) = put(good);
    assert_eq!(status, 200, "{text}");
    assert!(text.contains(r#""tools":["Read"]"#), "{text}");
    f.stop();
}

#[test]
fn a_removal_is_for_the_hook_it_names() {
    let f = Fixture::new(&[]);
    let (a, b) = (hook(json!({"command": "a"})), hook(json!({"command": "b"})));
    let hooks = json!({"hooks": {"Stop": [a, b]}});
    std::fs::write(&f.local, hooks.to_string()).unwrap();
    let remove = |expect: Option<&Value>| {
        let mut body = json!({"event": "Stop", "index": 0});
        if let Some(group) = expect {
            body["expect"] = group.clone();
        }
        f.send("DELETE", "/api/hooks", body)
    };
    let (status, text) = remove(Some(&b));
    assert_eq!(status, 409, "{text}");
    assert_eq!(f.file(), hooks);
    assert_eq!(remove(Some(&a)).0, 200);
    assert_eq!(f.file(), json!({"hooks": {"Stop": [b]}}));
    // Header values aren't in the list, and the removal still finds its hook.
    let web = |v: &str| json!({"hooks": [{"type": "http", "url": "https://h/x", "headers": {"Authorization": v}}]});
    let stored = json!({"hooks": {"Stop": [b, web("marker")]}});
    std::fs::write(&f.local, stored.to_string()).unwrap();
    let (status, text) = f.send("GET", "/api/hooks", Value::Null);
    assert!(status == 200 && !text.contains("marker"), "{text}");
    let list: Value = serde_json::from_str(&text).unwrap();
    let shown = &list["scopes"][2]["hooks"]["Stop"][1];
    assert_eq!(*shown, web("[REDACTED]"));
    let named = json!({"event": "Stop", "index": 1, "expect": shown});
    assert_eq!(f.send("DELETE", "/api/hooks", named).0, 200);
    assert_eq!(f.file(), json!({"hooks": {"Stop": [b]}}));
    // The page doesn't say which.
    assert_eq!(remove(None).0, 200);
    assert_eq!(f.file(), json!({"hooks": {}}));
    f.stop();
}

#[test]
fn a_chat_says_which_settings_file_is_not_used() {
    let script = json!({"control": {"get_settings": {
        "effective": {}, "sources": [],
        "errors": [{"file": "/w/settings.json", "path": "env", "message": "Expected object"}],
    }}});
    let f = Fixture::new(&[("FAKE_CLAUDE_SCRIPT", &script.to_string())]);
    let id = f.server.create_session(&f.world);
    let mut stream = f.server.open_stream(&id);
    let want = "Claude Code found a problem in /w/settings.json: env: Expected object";
    let text = read_until(&mut stream, want, Duration::from_secs(20));
    assert!(text.contains(r#""subtype":"informational""#));
    f.stop();
}
