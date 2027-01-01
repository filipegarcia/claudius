//! GF359: what only the launcher gave this server doesn't reach what the
//! server starts.
#![cfg(unix)]

mod common;

use common::{Server, World, http};
use serde_json::Value;

#[test]
fn a_command_does_not_get_the_servers_node_env() {
    let world = World::new();
    for (given, want) in [("production", "unset"), ("test", "test")] {
        let server = Server::spawn(&world, &[("NODE_ENV", given)]);
        let id = server.create_session(&world);
        let (status, body) = http(
            server.port,
            "POST",
            &format!("/api/sessions/{id}/bash"),
            r#"{"command":"echo ${NODE_ENV-unset}"}"#,
        );
        assert_eq!(status, 200, "{body}");
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["stdout"].as_str().map(str::trim), Some(want));
        // Still read for what it says about the server itself.
        let (status, _) = http(
            server.port,
            "POST",
            &format!("/api/sessions/{id}/dev-broadcast"),
            "{}",
        );
        assert_eq!(status, if given == "production" { 404 } else { 400 });
    }
}
