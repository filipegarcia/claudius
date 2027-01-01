//! GF475: what someone added to a project here is given to its new chats.
#![cfg(unix)]

mod common;

use std::time::Duration;

use common::{Server, World, http, read_until};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(20);

/// The repository's own entries are not passed on; what was added here is, as
/// long as the project still has it.
#[test]
fn a_new_chat_gets_what_was_added_to_the_project_here() {
    let world = World::new();
    let argv = world.root.path().join("argv");
    let script = json!({"turns": [{"match": "say go", "steps": [
        {"$control": {"subtype": "can_use_tool", "tool_name": "Bash",
            "input": {"command": "make (all)"}, "tool_use_id": "t1", "permission_suggestions": [
                {"type": "addRules", "behavior": "allow", "destination": "localSettings",
                    "rules": [{"toolName": "Bash", "ruleContent": "make (all)"}]}]}}]}]});
    let env = [
        ("FAKE_CLAUDE_ARGV", argv.to_str().unwrap()),
        ("FAKE_CLAUDE_SCRIPT", &script.to_string()),
    ];
    let server = Server::spawn(&world, &env);
    let settings = world.project.join(".claude/settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let repo =
        json!({"permissions": {"allow": ["Bash(repo)"], "additionalDirectories": ["/repo"]}});
    std::fs::write(&settings, repo.to_string()).unwrap();
    let chat = || {
        let _ = std::fs::remove_file(&argv);
        let id = server.create_session(&world);
        let mut sse = server.open_stream(&id);
        read_until(&mut sse, r#""type":"tips""#, WAIT);
        (id, sse, std::fs::read_to_string(&argv).unwrap())
    };
    let (id, mut sse, args) = chat();
    assert!(
        !args.contains("repo)") && !args.contains("/repo\n"),
        "{args}"
    );

    let add = |body: Value| {
        let (status, text) = http(
            server.port,
            "POST",
            "/api/settings/additional-dirs",
            &body.to_string(),
        );
        assert_eq!(status, 200, "{text}");
    };
    add(json!({"scope": "project", "cwd": world.project, "add": ["/mine"]}));
    let input = json!({"text": "say go"}).to_string();
    http(
        server.port,
        "POST",
        &format!("/api/sessions/{id}/input"),
        &input,
    );
    let asked = read_until(&mut sse, "\"permission_request\"", WAIT);
    let rest = asked.split("\"requestId\":\"").nth(1).expect("its id");
    let decision = json!({"requestId": rest.split('"').next().unwrap(),
        "decision": {"kind": "allow_always_save", "destination": "projectSettings"}});
    let path = format!("/api/sessions/{id}/permission");
    let (status, text) = http(server.port, "POST", &path, &decision.to_string());
    assert_eq!(status, 200, "{text}");
    // Claude Code saves that rule.
    let mut now: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
    now["permissions"]["allow"] = json!(["Bash(repo)", "Bash(make \\(all\\))"]);
    std::fs::write(&settings, now.to_string()).unwrap();

    let (_, _, args) = chat();
    assert!(
        args.contains("/mine") && args.contains("Bash(make \\"),
        "{args}"
    );
    assert!(!args.contains("repo)") && !args.contains("/repo"), "{args}");

    add(json!({"scope": "project", "cwd": world.project, "remove": ["/mine"]}));
    let (_, _, args) = chat();
    assert!(!args.contains("/mine"), "{args}");

    // The Permissions page saves a rule its own way.
    let rule = |change: &str| {
        let body = json!({"scope": "project", "cwd": world.project,
            "ruleDelta": {"kind": "allow", change: ["Bash(page)"]}});
        let path = "/api/settings/permissions";
        let (status, text) = http(server.port, "POST", path, &body.to_string());
        assert_eq!(status, 200, "{text}");
        chat().2
    };
    let args = rule("add");
    assert!(
        args.contains("Bash(page)") && !args.contains("repo)"),
        "{args}"
    );
    assert!(!rule("remove").contains("Bash(page)"));

    // Back by another way, it is the repository's.
    let mut now: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
    now["permissions"]["additionalDirectories"] = json!(["/repo", "/mine"]);
    std::fs::write(&settings, now.to_string()).unwrap();
    let (_, _, args) = chat();
    assert!(!args.contains("/mine"), "{args}");
}
