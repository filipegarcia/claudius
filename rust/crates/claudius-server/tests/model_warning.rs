//! CC 2.1.316 / 2.1.323 on the real binary (U21c1): `POST
//! /api/sessions/:id/model` with `source: "chat_command"` to an id Claude
//! Code won't recognize answers `{ok, model, unrecognizedModelWarning,
//! unrecognizedModelWarningId}` (in that order, app/api/sessions/[id]/model/route.ts),
//! and the `model_changed` broadcast carries the same text and id
//! (lib/server/session.ts `setModel`). A known id, a `[1m]`-tagged one, an
//! empty one or a picker switch answers `{ok, model}` alone. The window is
//! 1M, or 200K under `CLAUDE_CODE_DISABLE_1M_CONTEXT` (the process env or a
//! settings `env` block). A `null` settings file makes `setModel` throw:
//! Next's empty 500. The rules themselves are replayed against the TS in
//! claudius-core's `tests/model_recognition_golden.rs`.
#![cfg(unix)]

mod common;

use std::net::TcpStream;
use std::time::Duration;

use common::{Server, World, read_until, request};
use serde_json::{Value, json};

/// The engine's gates outside `CLAUDE_*` (which the harness strips), off
/// whatever the shell running the tests says: `""` is no switch and no
/// window.
const NO_GATES: [(&str, &str); 2] = [("DISABLE_AUTO_COMPACT", ""), ("DISABLE_COMPACT", "")];

fn text(model: &str, window: &str) -> String {
    format!(
        "Claude Code doesn't recognize the model \\\"{model}\\\", so it assumes a context window of {window} tokens. Update Claudius, or set the window."
    )
}

fn post_model(server: &Server, id: &str, body: Value) -> (u16, Option<String>, String) {
    let body = body.to_string();
    request(
        server.port,
        "POST",
        &format!("/api/sessions/{id}/model"),
        Some(body.as_bytes()),
    )
}

/// A chat-command switch to `model`: `(status, body)`, the body checked to be
/// JSON.
fn chat_command(server: &Server, id: &str, model: &str) -> (u16, String) {
    let (st, ct, body) = post_model(
        server,
        id,
        json!({"model": model, "source": "chat_command"}),
    );
    assert_eq!(ct.as_deref(), Some("application/json"), "{body}");
    (st, body)
}

/// `randomUUID()`: a lowercase version-4 UUID.
fn assert_uuid_v4(id: &str) {
    let groups: Vec<&str> = id.split('-').collect();
    assert_eq!(
        groups.iter().map(|g| g.len()).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12],
        "{id}"
    );
    assert!(
        id.chars()
            .all(|c| c == '-' || c.is_ascii_digit() || ('a'..='f').contains(&c)),
        "{id}"
    );
    assert!(groups[2].starts_with('4'), "{id}");
    assert!(matches!(&groups[3][..1], "8" | "9" | "a" | "b"), "{id}");
}

/// The warning reply for `model`: its id, after checking the body byte for
/// byte around it.
fn warned(server: &Server, id: &str, model: &str, window: &str) -> String {
    let (st, body) = chat_command(server, id, model);
    assert_eq!(st, 200, "{body}");
    let head = format!(
        r#"{{"ok":true,"model":"{model}","unrecognizedModelWarning":"{}","unrecognizedModelWarningId":""#,
        text(model, window)
    );
    let warning_id = body
        .strip_prefix(&head)
        .and_then(|rest| rest.strip_suffix(r#""}"#))
        .unwrap_or_else(|| panic!("{body}"));
    assert_uuid_v4(warning_id);
    warning_id.to_owned()
}

/// The `data:` line of the `model_changed` that carries `warning_id`.
fn broadcast(sse: &mut TcpStream, warning_id: &str) -> String {
    let seen = read_until(sse, warning_id, Duration::from_secs(10));
    seen.split('\n')
        .filter_map(|l| l.strip_prefix("data: "))
        .find(|d| d.contains(warning_id))
        .unwrap()
        .trim_end()
        .to_owned()
}

#[test]
fn a_chat_command_switch_to_an_unknown_id_warns_on_the_reply_and_the_broadcast() {
    let world = World::new();
    let server = Server::spawn(&world, &NO_GATES);
    let id = server.create_session(&world);
    let mut sse = server.open_stream(&id);

    // Recognized: a family id of any version, and the catalog's own id (the
    // fake CLI lists `fake-model`).
    for model in ["claude-opus-9-1", "fake-model", "opus", "sonnet-5.5"] {
        let (st, body) = chat_command(&server, &id, model);
        assert_eq!(
            (st, body),
            (200, format!(r#"{{"ok":true,"model":"{model}"}}"#)),
        );
    }

    // Unknown: the warning, its id, and the same pair on the broadcast,
    // after the event's own keys.
    let first = warned(&server, &id, "my-gateway-model", "1m");
    assert_eq!(
        broadcast(&mut sse, &first),
        format!(
            r#"{{"type":"model_changed","model":"my-gateway-model","source":"chat_command","unrecognizedModelWarning":"{}","unrecognizedModelWarningId":"{first}"}}"#,
            text("my-gateway-model", "1m")
        )
    );
    // The same switch again is a new warning with a new id.
    let again = warned(&server, &id, "my-gateway-model", "1m");
    assert_ne!(again, first);
    broadcast(&mut sse, &again);
    // The id is sanitized in the text, not in `model`.
    let (st, body) = chat_command(&server, &id, "gw model<1>");
    assert_eq!(st, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["model"], "gw model<1>");
    assert_eq!(
        v["unrecognizedModelWarning"].as_str().unwrap(),
        text("gwmodel1", "1m").replace("\\\"", "\"")
    );

    // A `[1m]`-tagged id honours the 1M opt-in; an empty id is passed on as
    // is (the TS `setModel("")`, U21c1a) and an absent one resets, neither
    // warning; a picker switch never warns.
    for (body, model) in [
        (
            json!({"model": "my-gateway-model[1m]", "source": "chat_command"}),
            json!("my-gateway-model[1m]"),
        ),
        (json!({"model": "", "source": "chat_command"}), json!("")),
        (json!({"source": "chat_command"}), Value::Null),
        (
            json!({"model": "my-gateway-model"}),
            json!("my-gateway-model"),
        ),
        (
            json!({"model": "my-gateway-model", "source": "picker"}),
            json!("my-gateway-model"),
        ),
        (
            json!({"model": "my-gateway-model", "source": "CHAT_COMMAND"}),
            json!("my-gateway-model"),
        ),
    ] {
        let (st, _, got) = post_model(&server, &id, body.clone());
        assert_eq!(
            (st, got),
            (200, json!({"ok": true, "model": model}).to_string()),
            "{body}"
        );
    }
    server.stop(Duration::from_secs(20));
}

#[test]
fn disable_1m_context_keeps_the_200k_window_and_drops_the_1m_opt_in() {
    let world = World::new();
    let mut env = NO_GATES.to_vec();
    env.push(("CLAUDE_CODE_DISABLE_1M_CONTEXT", "1"));
    let server = Server::spawn(&world, &env);
    let id = server.create_session(&world);
    warned(&server, &id, "my-gateway-model", "200k");
    warned(&server, &id, "my-gateway-model[1m]", "200k");
    server.stop(Duration::from_secs(20));
}

#[test]
fn settings_gates_and_env_blocks_apply_per_layer() {
    let world = World::new();
    let server = Server::spawn(&world, &NO_GATES);
    let id = server.create_session(&world);
    let project_claude = world.project.join(".claude");
    std::fs::create_dir_all(&project_claude).unwrap();
    let local = project_claude.join("settings.local.json");

    // A settings `env` block reaches the gates.
    std::fs::write(
        &local,
        r#"{"env": {"CLAUDE_CODE_DISABLE_1M_CONTEXT": "true"}}"#,
    )
    .unwrap();
    warned(&server, &id, "my-gateway-model", "200k");
    // A configured window suppresses it; so does an override naming the id.
    for settings in [
        r#"{"autoCompactWindow": 300000}"#,
        r#"{"modelSettings": {"my-gateway-model": {"autoCompactWindow": 128000}}}"#,
        r#"{"autoCompactEnabled": false}"#,
        r#"{"modelOverrides": {"claude-opus-4-8": "my-gateway-model"}}"#,
        r#"{"env": {"CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT": "1"}}"#,
        r#"{"__proto__": {"autoCompactEnabled": false}}"#,
    ] {
        std::fs::write(&local, settings).unwrap();
        assert_eq!(
            chat_command(&server, &id, "my-gateway-model"),
            (200, r#"{"ok":true,"model":"my-gateway-model"}"#.to_owned()),
            "{settings}"
        );
    }

    // A literal `null` file throws out of `setModel` after the switch:
    // Next's empty 500, no content type. A picker switch doesn't read it.
    std::fs::write(&local, "null").unwrap();
    let (st, ct, body) = post_model(
        &server,
        &id,
        json!({"model": "my-gateway-model", "source": "chat_command"}),
    );
    assert_eq!((st, ct, body.as_str()), (500, None, ""));
    let (st, _, body) = post_model(&server, &id, json!({"model": "gpt-x", "source": "picker"}));
    assert_eq!((st, body.as_str()), (200, r#"{"ok":true,"model":"gpt-x"}"#));
    // A known id throws too: the settings are merged before the id is
    // looked at. Only an empty id returns first.
    let (st, ct, body) = post_model(
        &server,
        &id,
        json!({"model": "opus", "source": "chat_command"}),
    );
    assert_eq!((st, ct, body.as_str()), (500, None, ""));
    let (st, _, body) = post_model(
        &server,
        &id,
        json!({"model": null, "source": "chat_command"}),
    );
    assert_eq!((st, body.as_str()), (200, r#"{"ok":true,"model":null}"#));
    // A file that doesn't parse counts as `{}`.
    std::fs::write(&local, "{bad").unwrap();
    warned(&server, &id, "my-gateway-model", "1m");
    server.stop(Duration::from_secs(20));
}
