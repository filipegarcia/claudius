//! `POST /api/mcp/:name/sign-in` and `../callback` (GF505) against the real
//! binary and the fake CLI: what the CLI is sent is what the SDK's
//! `mcpAuthenticate(name)` and `mcpSubmitOAuthCallbackUrl(name, url)` send,
//! and its replies are in the shape CLI 2.1.358 gave a local test server.
#![cfg(unix)]

mod common;

use common::{Server, World, http, read_until};
use serde_json::{Value, json};
use std::time::Duration;

const ADDRESS: &str = "http://localhost:4000/callback?code=never-kept&state=s";

#[test]
fn a_sign_in_goes_through_the_live_session() {
    let world = World::new();
    let log = world.root.path().join("stdin.log");
    let script = json!({"control": {
        "mcp_authenticate": {"authUrl": "https://example.com/authorize", "requiresUserAction": true,
                             "callbackExpected": true, "callbackPort": 4000},
        "mcp_oauth_callback_url": {},
    }});
    let (script, log_env) = (script.to_string(), log.display().to_string());
    let env = [
        ("FAKE_CLAUDE_LOG", log_env.as_str()),
        ("FAKE_CLAUDE_SCRIPT", script.as_str()),
    ];
    let server = Server::spawn(&world, &env);
    let id = server.create_session(&world);
    let mut sse = server.open_stream(&id);
    read_until(&mut sse, r#""type":"tips""#, Duration::from_secs(10));

    let post = |path: &str, body: Value| {
        let (status, text) = http(server.port, "POST", path, &body.to_string());
        (status, serde_json::from_str::<Value>(&text).unwrap())
    };
    let start = "/api/mcp/my%20server/sign-in";
    let finish = "/api/mcp/my%20server/sign-in/callback";
    assert_eq!(
        post(start, json!({"sessionId": id})),
        (
            200,
            json!({"authUrl": "https://example.com/authorize", "requiresUserAction": true})
        )
    );
    assert_eq!(
        post(finish, json!({"sessionId": id, "callbackUrl": ADDRESS})),
        (200, json!({"ok": true}))
    );
    for (path, body, status, error) in [
        (start, json!({}), 400, "sessionId required"),
        (start, json!({"sessionId": "x"}), 404, "session not found"),
        (
            finish,
            json!({"sessionId": id}),
            400,
            "callbackUrl required",
        ),
        (
            finish,
            json!({"sessionId": "x", "callbackUrl": ADDRESS}),
            404,
            "session not found",
        ),
    ] {
        assert_eq!(post(path, body), (status, json!({"error": error})));
    }

    let sent: Vec<Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|m| m["request"].clone())
        .filter(|r| r["serverName"].is_string())
        .collect();
    assert_eq!(
        sent,
        [
            json!({"subtype": "mcp_authenticate", "serverName": "my server"}),
            json!({"subtype": "mcp_oauth_callback_url", "serverName": "my server", "callbackUrl": ADDRESS}),
        ]
    );
}
