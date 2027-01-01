//! GF506: a workspace opened through a link, whose folder name has a
//! decomposed accent. Claude Code names its folders by the real, composed
//! path; the TS app by the path as it is stored. Both are found.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};

use claudius_core::paths::{encode_project_dir, sdk_project_dir_name};
use common::{Server, World, http};
use serde_json::{Value, json};

const NEW: &str = "11111111-1111-4111-8111-111111111111";
const OLD: &str = "22222222-2222-4222-8222-222222222222";

fn call(server: &Server, method: &str, path: &str, body: Value) -> Value {
    let body = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let (status, text) = http(server.port, method, path, &body);
    assert!(status < 300, "{method} {path}: {status} {text}");
    serde_json::from_str(&text).unwrap()
}

fn chat(folder: &Path, id: &str, cwd: &str) {
    std::fs::create_dir_all(folder).unwrap();
    let at = "2026-12-30T10:00:00.000Z";
    let lines = [
        json!({"type": "user", "uuid": format!("{id}u"), "sessionId": id, "cwd": cwd,
            "timestamp": at, "message": {"role": "user", "content": "find the needle"}}),
        json!({"type": "assistant", "uuid": format!("{id}a"), "sessionId": id, "cwd": cwd,
            "timestamp": at, "requestId": id, "message": {"id": id, "role": "assistant",
                "model": "claude-opus-4-8", "content": [{"type": "text", "text": "here"}],
                "usage": {"input_tokens": 1000, "output_tokens": 1000}}}),
    ];
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(folder.join(format!("{id}.jsonl")), text).unwrap();
}

fn names(v: &Value, list: &str, key: &str) -> Vec<String> {
    let all = v[list].as_array().unwrap().iter();
    let mut all: Vec<String> = all.map(|x| x[key].as_str().unwrap().to_owned()).collect();
    all.sort();
    all
}

#[test]
fn both_folders_of_a_linked_workspace_are_found() {
    let world = World::new();
    let root = world.root.path().canonicalize().unwrap();
    let real = root.join("Cafe\u{301}");
    std::fs::create_dir_all(&real).unwrap();
    let link = root.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let link = link.display().to_string();
    let mut composed = real.display().to_string();
    if cfg!(target_os = "macos") {
        composed = composed.replace("e\u{301}", "\u{e9}");
    }
    let claude: PathBuf = world.config.join("projects");
    let claude = claude.join(sdk_project_dir_name(&composed));
    let old = world.home.join(".claude/projects");
    let old = old.join(encode_project_dir(&link));
    chat(&claude, NEW, &composed);
    chat(&old, OLD, &link);
    let server = Server::spawn(&world, &[("CLAUDIUS_DISABLE_LITELLM", "1")]);
    call(
        &server,
        "POST",
        "/api/workspaces",
        json!({"name": "linked", "rootPath": link}),
    );
    let both = [NEW, OLD];

    let v = call(
        &server,
        "GET",
        &format!("/api/cost?cwd={link}"),
        Value::Null,
    );
    assert_eq!(names(&v, "bySession", "sessionId"), both, "{v}");
    let v = call(
        &server,
        "GET",
        &format!("/api/sessions/search?q=needle&dir={link}"),
        Value::Null,
    );
    assert_eq!(names(&v, "matches", "sessionId"), both, "{v}");

    // A memory the TS app saved stays, and is changed where it is.
    std::fs::create_dir_all(old.join("memory")).unwrap();
    let text = "---\nname: a\ndescription: b\ntype: user\n---\n\nold";
    std::fs::write(old.join("memory/old.md"), text).unwrap();
    let auto = format!("/api/memory/auto?cwd={link}");
    let new = json!({"filename": "new.md", "type": "user", "name": "n",
        "description": "d", "body": "new"});
    call(&server, "POST", &auto, new);
    assert!(claude.join("memory/new.md").is_file());
    assert!(claude.join("memory/MEMORY.md").is_file());
    let v = call(&server, "GET", &auto, Value::Null);
    assert_eq!(
        names(&v, "files", "name"),
        ["MEMORY.md", "new.md", "old.md"]
    );
    let one = format!("{auto}&filename=old.md");
    call(&server, "PATCH", &one, json!({"body": "changed"}));
    let text = std::fs::read_to_string(old.join("memory/old.md")).unwrap();
    assert!(text.ends_with("changed"), "{text}");
    call(&server, "DELETE", &one, Value::Null);
    assert!(!old.join("memory/old.md").exists());

    // The folder the user chose goes before Claude Code's usual one.
    let chosen = root.join("chosen");
    let settings = json!({"autoMemoryDirectory": chosen}).to_string();
    std::fs::create_dir_all(real.join(".claude")).unwrap();
    std::fs::write(real.join(".claude/settings.local.json"), settings).unwrap();
    let v = call(&server, "GET", &auto, Value::Null);
    assert_eq!(v["dir"], json!(chosen), "{v}");
}
