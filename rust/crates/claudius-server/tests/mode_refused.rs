//! CC 2.1.314 on the real binary (R14s): `POST /api/sessions/:id/mode`
//! answers 409 `{ok: false, mode, refused: {requested, reason}}` when the
//! engine refused the switch (an error `control_response`), with the mode
//! still in use, and otherwise 200 `{ok: true, mode}` with the mode actually
//! applied (coercions included), as the TS route builds them. The client
//! half (`claudius_client::prompts`' `mode_settled`, U01q) reads `mode`,
//! `refused.requested` and `refused.reason` from the 409's body.
#![cfg(unix)]

mod common;

use common::{Server, World, request};
use serde_json::{Value, json};

const REFUSAL: &str =
    "set_permission_mode:bypassPermissions rejected \u{2014} disabled by settings";

fn post_mode(server: &Server, id: &str, mode: &str) -> (u16, Option<String>, String) {
    let body = json!({"mode": mode}).to_string();
    request(
        server.port,
        "POST",
        &format!("/api/sessions/{id}/mode"),
        Some(body.as_bytes()),
    )
}

fn get_mode(server: &Server, id: &str) -> String {
    let (st, _, body) = request(
        server.port,
        "GET",
        &format!("/api/sessions/{id}/mode"),
        None,
    );
    assert_eq!(st, 200, "{body}");
    serde_json::from_str::<Value>(&body).unwrap()["mode"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_refused_switch_is_a_409_with_the_mode_in_use() {
    let world = World::new();
    // Auto mode is off in the user settings (the auto coercion below), and
    // so is the feedback nudge.
    let user = world.home.join(".claude");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(
        user.join("settings.json"),
        r#"{"feedbackSurveyRate": 0, "disableAutoMode": "disable"}"#,
    )
    .unwrap();
    // The engine refuses the first switch and takes every later one.
    let script = json!({"control": {"set_permission_mode": {"$sequence": [
        {"$error": REFUSAL},
        {"$response": {}},
    ]}}})
    .to_string();
    let server = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", &script)]);
    let id = server.create_session(&world);

    let (st, ct, body) = post_mode(&server, &id, "bypassPermissions");
    assert_eq!(st, 409, "{body}");
    assert_eq!(ct.as_deref(), Some("application/json"));
    // `NextResponse.json({ok: false, mode, refused}, {status: 409})`, keys
    // in that order, the reason as the CLI sent it.
    assert_eq!(
        body,
        format!(
            r#"{{"ok":false,"mode":"default","refused":{{"requested":"bypassPermissions","reason":"{REFUSAL}"}}}}"#
        )
    );
    // What the client reads to revert the pill and raise the notice.
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["mode"], "default");
    assert_eq!(v["refused"]["requested"], "bypassPermissions");
    assert_eq!(v["refused"]["reason"], REFUSAL);
    assert_eq!(get_mode(&server, &id), "default");

    // An accepted switch answers with the mode applied: auto, off in the
    // user settings, applies as default.
    let (st, _, body) = post_mode(&server, &id, "auto");
    assert_eq!(
        (st, body.as_str()),
        (200, r#"{"ok":true,"mode":"default"}"#)
    );
    let (st, _, body) = post_mode(&server, &id, "plan");
    assert_eq!((st, body.as_str()), (200, r#"{"ok":true,"mode":"plan"}"#));
    assert_eq!(get_mode(&server, &id), "plan");

    // An invalid mode is still the 400, before the engine is asked.
    let (st, _, body) = post_mode(&server, &id, "bogus");
    assert_eq!((st, body.as_str()), (400, r#"{"error":"invalid mode"}"#));
    assert_eq!(get_mode(&server, &id), "plan");
    server.stop(std::time::Duration::from_secs(20));
}

#[test]
fn switches_posted_together_apply_in_turn() {
    let world = World::new();
    let user = world.home.join(".claude");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("settings.json"), r#"{"feedbackSurveyRate": 0}"#).unwrap();
    // The first switch's reply waits for the gate (the CLI reads nothing
    // else meanwhile), then refuses; the second is taken.
    let script = json!({"control": {"set_permission_mode": {"$sequence": [
        {"$before": [{"$wait_file": "gate"}], "$error": REFUSAL},
        {"$response": {}},
    ]}}})
    .to_string();
    let server = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", &script)]);
    let id = server.create_session(&world);
    let first = {
        let (port, id) = (server.port, id.clone());
        std::thread::spawn(move || {
            let body = json!({"mode": "bypassPermissions"}).to_string();
            request(
                port,
                "POST",
                &format!("/api/sessions/{id}/mode"),
                Some(body.as_bytes()),
            )
        })
    };
    // The first one is in (the session shows its pick while the engine
    // answers), then the second is posted behind it.
    common::wait_until(
        "the first switch",
        std::time::Duration::from_secs(20),
        || get_mode(&server, &id) == "bypassPermissions",
    );
    let second = {
        let (port, id) = (server.port, id.clone());
        std::thread::spawn(move || {
            let body = json!({"mode": "acceptEdits"}).to_string();
            request(
                port,
                "POST",
                &format!("/api/sessions/{id}/mode"),
                Some(body.as_bytes()),
            )
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    // Still waiting its turn: the first one's pick is what's shown.
    assert!(!second.is_finished());
    assert_eq!(get_mode(&server, &id), "bypassPermissions");
    std::fs::write(world.project.join("gate"), "").unwrap();
    let (st, _, body) = first.join().unwrap();
    assert_eq!(st, 409, "{body}");
    // Rolled back to the mode the engine answered for, not to a pick still
    // waiting behind it.
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["mode"],
        "default"
    );
    let (st, _, body) = second.join().unwrap();
    assert_eq!(
        (st, body.as_str()),
        (200, r#"{"ok":true,"mode":"acceptEdits"}"#)
    );
    assert_eq!(get_mode(&server, &id), "acceptEdits");
    server.stop(std::time::Duration::from_secs(20));
}
