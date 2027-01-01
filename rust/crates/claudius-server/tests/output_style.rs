//! `GET /api/sessions/:id/output-style` against the real binary and fake
//! CLI: the CLI's own style list when its `initialize` reports one, the
//! static fallback when `initialize` fails.
#![cfg(unix)]

mod common;

use std::time::Duration;

use common::{Server, World, http};
use serde_json::{Value, json};

fn get(server: &Server, id: &str) -> (u16, Value) {
    let (st, body) = http(
        server.port,
        "GET",
        &format!("/api/sessions/{id}/output-style"),
        "",
    );
    (st, serde_json::from_str(&body).unwrap())
}

#[test]
fn lists_the_clis_styles_and_falls_back_without_them() {
    let world = World::new();
    let script = json!({"initialize": {
        "output_style": "concise",
        "available_output_styles": ["default", "concise", "my-plugin-style"],
    }});
    let server = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", &script.to_string())]);
    let id = server.create_session(&world);
    assert_eq!(
        get(&server, &id),
        (
            200,
            json!({"current": "concise", "available": ["default", "concise", "my-plugin-style"], "source": "session"})
        )
    );
    server.stop(Duration::from_secs(15));

    let world = World::new();
    let script = json!({"control": {"initialize": {"$error": "initialize refused"}}});
    let server = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", &script.to_string())]);
    let id = server.create_session(&world);
    assert_eq!(
        get(&server, &id),
        (
            200,
            json!({"current": "default", "available": ["default", "Proactive", "Concise", "Explanatory", "Learning"], "source": "fallback"})
        )
    );
    assert_eq!(
        get(&server, "00000000-0000-0000-0000-000000000000"),
        (404, json!({"error": "session not found"}))
    );
    server.stop(Duration::from_secs(15));
}

/// GF843: saved as Claude Code spells it, and nothing it doesn't have.
#[test]
fn a_style_is_saved_by_its_real_name() {
    let world = World::new();
    let local = world.project.join(".claude/settings.local.json");
    std::fs::create_dir_all(local.parent().unwrap()).unwrap();
    // From an earlier version.
    std::fs::write(&local, r#"{"a": 1, "outputStyle": "explanatory"}"#).unwrap();
    let saved = || {
        let text = std::fs::read_to_string(&local).unwrap();
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let script = json!({"initialize": {
        "output_style": "explanatory",
        "available_output_styles": ["default", "Concise", "Explanatory", "my-plugin:Mine"],
    }});
    let server = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", &script.to_string())]);
    let id = server.create_session(&world);
    assert_eq!(saved(), json!({"a": 1, "outputStyle": "Explanatory"}));
    assert_eq!(get(&server, &id).1["current"], "Explanatory");
    let set = |name: &str| {
        let path = format!("/api/sessions/{id}/output-style");
        let body = json!({"outputStyle": name}).to_string();
        let (st, body) = http(server.port, "PATCH", &path, &body);
        (st, serde_json::from_str::<Value>(&body).unwrap())
    };
    for (name, real) in [
        ("concise", "Concise"),
        ("my-plugin:mine", "my-plugin:Mine"),
        ("learning", "Learning"),
    ] {
        assert_eq!(set(name), (200, json!({"ok": true, "outputStyle": real})));
        assert_eq!(saved()["outputStyle"], real);
    }
    let (status, body) = set("developer");
    assert_eq!(status, 400);
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("no output style \"developer\""), "{error}");
    assert_eq!(saved()["outputStyle"], "Learning");
    server.stop(Duration::from_secs(15));
}
